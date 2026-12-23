// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

// Package main serves sanitized public road disruptions for NSW and London over loopback.
package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"html"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"sync"
	"sync/atomic"
	"time"
	"unicode/utf8"
)

const (
	version          = "0.3.3"
	defaultSourceURL = "https://data.livetraffic.com/traffic/hazards/incident-open.json"
	tflSourceURL     = "https://api.tfl.gov.uk/Road/all/Disruption?stripContent=true"
	nswSourceHost    = "data.livetraffic.com"
	tflSourceHost    = "api.tfl.gov.uk"
	maxBodyBytes     = 2 << 20
	maxIncidents     = 100
	cacheTTL         = 120 * time.Second
	fetchTimeout     = 45 * time.Second
)

var tagsRE = regexp.MustCompile(`<[^>]*>`)

type incident struct {
	ID        string  `json:"id"`
	Category  string  `json:"category"`
	Title     string  `json:"title"`
	Road      string  `json:"road"`
	Suburb    string  `json:"suburb"`
	Advice    string  `json:"advice"`
	Latitude  float64 `json:"latitude"`
	Longitude float64 `json:"longitude"`
}

type incidentsResponse struct {
	Source        string     `json:"source"`
	LastPublished string     `json:"lastPublished"`
	Stale         bool       `json:"stale"`
	Error         string     `json:"error,omitempty"`
	Incidents     []incident `json:"incidents"`
}

type healthResponse struct {
	Version          string `json:"version"`
	FeedFresh        bool   `json:"feedFresh"`
	LastPublished    string `json:"lastPublished,omitempty"`
	EgressProxy      string `json:"egressProxy"`
	EgressInterface  string `json:"egressInterface,omitempty"`
	EgressReady      bool   `json:"egressReady"`
	EgressRouteReady bool   `json:"egressRouteReady"`
}

type trafficFeed struct {
	LastPublished int64         `json:"lastPublished"`
	Features      []feedFeature `json:"features"`
}

type feedFeature struct {
	ID       json.RawMessage `json:"id"`
	Geometry struct {
		Type        string          `json:"type"`
		Coordinates json.RawMessage `json:"coordinates"`
	} `json:"geometry"`
	Properties struct {
		MainCategory string `json:"mainCategory"`
		DisplayName  string `json:"displayName"`
		AdviceA      string `json:"adviceA"`
		AdviceB      string `json:"adviceB"`
		AdviceC      string `json:"adviceC"`
		Roads        []struct {
			MainStreet  string `json:"mainStreet"`
			CrossStreet string `json:"crossStreet"`
			Suburb      string `json:"suburb"`
		} `json:"roads"`
	} `json:"properties"`
}

type cachedFeed struct {
	Response  incidentsResponse
	FetchedAt time.Time
}

type trafficService struct {
	sourceURL     string
	client        *http.Client
	egress        *egressProxy
	now           func() time.Time
	parse         func([]byte) (incidentsResponse, error)
	retryInterval time.Duration
	nextAttempt   time.Time // guarded by refresh

	mu               sync.RWMutex
	refresh          chan struct{}
	lastEgressFailed atomic.Bool
	cache            cachedFeed
}

type trafficSourceCheck func(*url.URL) error

func newTrafficService(source string) (*trafficService, error) {
	egress, err := newEgressProxy("", "")
	if err != nil {
		return nil, err
	}
	return newTrafficServiceWithEgress(source, egress)
}

func newTrafficServiceWithEgress(source string, egress *egressProxy) (*trafficService, error) {
	return newTrafficServiceWithSourceCheck(source, defaultSourceURL, egress, requireTrafficSourceHost(nswSourceHost))
}

func newLondonTrafficServiceWithEgress(source string, egress *egressProxy) (*trafficService, error) {
	return newTrafficServiceWithSourceCheck(source, tflSourceURL, egress, requireTrafficSourceHost(tflSourceHost))
}

// newTrafficServiceWithSourceCheck applies the shared URL checks before the
// caller-supplied host policy. Fixture tests pass a permissive check from
// _test.go so loopback servers cannot become an installed configuration path.
func newTrafficServiceWithSourceCheck(source, fallback string, egress *egressProxy,
	check trafficSourceCheck) (*trafficService, error) {
	if strings.TrimSpace(source) == "" {
		source = fallback
	}
	u, err := url.Parse(source)
	if err != nil || u.Scheme != "https" || u.Host == "" || u.User != nil {
		return nil, errors.New("traffic source must be an absolute HTTPS URL without userinfo")
	}
	if check == nil {
		return nil, errors.New("traffic source host check is required")
	}
	if err := check(u); err != nil {
		return nil, err
	}
	if egress == nil {
		return nil, errors.New("traffic egress proxy is required")
	}
	return &trafficService{
		sourceURL:     u.String(),
		client:        egress.client(),
		egress:        egress,
		now:           time.Now,
		parse:         parseFeed,
		retryInterval: cacheTTL,
		refresh:       make(chan struct{}, 1),
	}, nil
}

func requireTrafficSourceHost(expected string) trafficSourceCheck {
	return func(u *url.URL) error {
		if !strings.EqualFold(u.Host, expected) {
			return fmt.Errorf("traffic source host %q is not allowlisted; expected %s on the default HTTPS port", u.Host, expected)
		}
		return nil
	}
}

func (s *trafficService) fetch(ctx context.Context) (incidentsResponse, error) {
	ctx, cancel := context.WithTimeout(ctx, fetchTimeout)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, s.sourceURL, nil)
	if err != nil {
		return incidentsResponse{}, fmt.Errorf("build traffic request: %w", err)
	}
	req.Header.Set("Accept", "application/json")
	req.Header.Set("User-Agent", "SCOURGE-Traffic/"+version)
	resp, err := s.client.Do(req)
	if err != nil {
		return incidentsResponse{}, fmt.Errorf("fetch traffic feed: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return incidentsResponse{}, fmt.Errorf("traffic feed returned HTTP %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxBodyBytes+1))
	if err != nil {
		return incidentsResponse{}, fmt.Errorf("read traffic feed: %w", err)
	}
	if len(body) > maxBodyBytes {
		return incidentsResponse{}, errors.New("traffic feed exceeds 2 MiB limit")
	}
	return s.parse(body)
}

func (s *trafficService) incidents(ctx context.Context) (incidentsResponse, bool, error) {
	if c, ok := s.freshCache(s.now()); ok {
		return c.Response, true, nil
	}
	if err := ctx.Err(); err != nil {
		return s.staleResponse(), false, err
	}
	select {
	case s.refresh <- struct{}{}:
		defer func() { <-s.refresh }()
	case <-ctx.Done():
		return s.staleResponse(), false, ctx.Err()
	}
	if c, ok := s.freshCache(s.now()); ok {
		return c.Response, true, nil
	}
	if s.now().Before(s.nextAttempt) {
		stale := s.staleResponse()
		if s.lastEgressFailed.Load() {
			stale.Error = egressUnavailableMessage
		}
		return stale, false, nil
	}
	response, err := s.fetch(ctx)
	if err == nil || ctx.Err() == nil {
		if s.retryInterval > 0 {
			s.nextAttempt = s.now().Add(s.retryInterval)
		}
	}
	if err != nil {
		stale := s.staleResponse()
		if errors.Is(err, errEgressUnavailable) {
			s.lastEgressFailed.Store(true)
			stale.Error = egressUnavailableMessage
		} else {
			s.lastEgressFailed.Store(false)
		}
		return stale, false, err
	}
	s.lastEgressFailed.Store(false)
	s.mu.Lock()
	s.cache = cachedFeed{Response: response, FetchedAt: s.now()}
	s.mu.Unlock()
	return response, true, nil
}

func (s *trafficService) freshCache(now time.Time) (cachedFeed, bool) {
	s.mu.RLock()
	c := s.cache
	s.mu.RUnlock()
	if c.FetchedAt.IsZero() || now.Sub(c.FetchedAt) >= cacheTTL {
		return cachedFeed{}, false
	}
	return c, true
}

func (s *trafficService) staleResponse() incidentsResponse {
	s.mu.RLock()
	c := s.cache
	s.mu.RUnlock()
	if c.FetchedAt.IsZero() {
		return incidentsResponse{Source: s.sourceURL, Stale: true, Incidents: []incident{}}
	}
	stale := c.Response
	stale.Stale = true
	stale.Incidents = []incident{}
	return stale
}

func (s *trafficService) health(ctx context.Context) healthResponse {
	result := healthResponse{Version: version, FeedFresh: false}
	if s.egress != nil {
		result.EgressProxy = s.egress.Addr()
		if status, err := s.egress.status(ctx); err == nil {
			result.EgressInterface = status.SelectedInterface
			result.EgressReady = status.Ready
			result.EgressRouteReady = status.RouteReady
		}
	}
	if c, ok := s.freshCache(s.now()); ok {
		result.FeedFresh = true
		result.LastPublished = c.Response.LastPublished
	}
	return result
}

func parseFeed(body []byte) (incidentsResponse, error) {
	var feed trafficFeed
	dec := json.NewDecoder(bytes.NewReader(body))
	if err := dec.Decode(&feed); err != nil {
		return incidentsResponse{}, fmt.Errorf("decode traffic feed: %w", err)
	}
	if err := dec.Decode(&struct{}{}); !errors.Is(err, io.EOF) {
		return incidentsResponse{}, errors.New("traffic feed contains trailing JSON")
	}
	if feed.LastPublished <= 0 {
		return incidentsResponse{}, errors.New("traffic feed has no valid lastPublished timestamp")
	}
	lastPublished := time.UnixMilli(feed.LastPublished).UTC().Format(time.RFC3339)
	items := make([]incident, 0, min(len(feed.Features), maxIncidents))
	for _, feature := range feed.Features {
		if len(items) == maxIncidents {
			break
		}
		if feature.Geometry.Type != "" && feature.Geometry.Type != "Point" {
			continue
		}
		var coordinates []float64
		if err := json.Unmarshal(feature.Geometry.Coordinates, &coordinates); err != nil || len(coordinates) < 2 {
			continue
		}
		longitude, latitude := coordinates[0], coordinates[1]
		if latitude < -45 || latitude > -9 || longitude < 110 || longitude > 160 {
			continue
		}
		road, suburb := "", ""
		if len(feature.Properties.Roads) > 0 {
			r := feature.Properties.Roads[0]
			road = cleanText(strings.TrimSpace(strings.TrimSpace(r.MainStreet+" / "+r.CrossStreet)), 160)
			suburb = cleanText(r.Suburb, 100)
		}
		advice := strings.Join(nonEmpty([]string{feature.Properties.AdviceA, feature.Properties.AdviceB, feature.Properties.AdviceC}), "; ")
		items = append(items, incident{
			ID:        cleanText(rawID(feature.ID), 64),
			Category:  cleanText(feature.Properties.MainCategory, 80),
			Title:     cleanText(feature.Properties.DisplayName, 180),
			Road:      road,
			Suburb:    suburb,
			Advice:    cleanText(advice, 240),
			Latitude:  latitude,
			Longitude: longitude,
		})
	}
	return incidentsResponse{Source: "Transport for NSW Live Traffic", LastPublished: lastPublished, Stale: false, Incidents: items}, nil
}

func nonEmpty(values []string) []string {
	out := make([]string, 0, len(values))
	for _, value := range values {
		value = cleanText(value, 240)
		if value != "" && !strings.EqualFold(value, "null") {
			out = append(out, value)
		}
	}
	return out
}

func cleanText(value string, limit int) string {
	value = tagsRE.ReplaceAllString(html.UnescapeString(value), " ")
	value = strings.Join(strings.Fields(value), " ")
	if len(value) > limit {
		value = value[:limit]
		for !utf8.ValidString(value) {
			value = value[:len(value)-1]
		}
	}
	return value
}

func rawID(raw json.RawMessage) string {
	var value string
	if json.Unmarshal(raw, &value) == nil {
		return value
	}
	return strings.TrimSpace(string(raw))
}
