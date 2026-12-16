// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

const fixture = `{"lastPublished":1797239372000,"features":[{"id":123,"geometry":{"coordinates":[151.2,-33.8]},"properties":{"mainCategory":"INCIDENT","displayName":"<b>Crash</b> &amp; delay","adviceA":"Use <i>alternate</i> route","adviceB":"null","roads":[{"mainStreet":"M1","crossStreet":"A2","suburb":"Sydney"}]}}]}`

func TestParseFeedSanitizesAndUsesGeoJSONCoordinateOrder(t *testing.T) {
	got, err := parseFeed([]byte(fixture))
	if err != nil {
		t.Fatal(err)
	}
	if got.Stale || len(got.Incidents) != 1 {
		t.Fatalf("unexpected response: %+v", got)
	}
	i := got.Incidents[0]
	if i.ID != "123" || i.Title != "Crash & delay" || i.Advice != "Use alternate route" {
		t.Fatalf("text mapping/sanitization failed: %+v", i)
	}
	if i.Latitude != -33.8 || i.Longitude != 151.2 || i.Road != "M1 / A2" || i.Suburb != "Sydney" {
		t.Fatalf("GeoJSON mapping failed: %+v", i)
	}
}

func TestServiceFreshCacheAndStaleFailure(t *testing.T) {
	var fail bool
	server := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		if fail {
			http.Error(w, "upstream failure", http.StatusBadGateway)
			return
		}
		w.Header().Set("Content-Type", "application/geo+json")
		_, _ = fmt.Fprint(w, fixture)
	}))
	defer server.Close()

	svc, err := newTrafficService(server.URL)
	if err != nil {
		t.Fatal(err)
	}
	svc.client = server.Client()
	now := time.Date(2026, 12, 14, 0, 0, 0, 0, time.UTC)
	svc.now = func() time.Time { return now }
	first, fresh, err := svc.incidents(context.Background())
	if err != nil || !fresh || first.Stale {
		t.Fatalf("initial fetch should be live: fresh=%v stale=%v err=%v", fresh, first.Stale, err)
	}
	_, fresh, err = svc.incidents(context.Background())
	if err != nil || !fresh {
		t.Fatalf("cache should be fresh: fresh=%v err=%v", fresh, err)
	}
	if got := svc.health(); !got.FeedFresh {
		t.Fatal("fresh cache should report a fresh feed")
	}
	fail = true
	now = now.Add(cacheTTL)
	stale, fresh, err := svc.incidents(context.Background())
	if err == nil || fresh || !stale.Stale || len(stale.Incidents) != 0 {
		t.Fatalf("failed refresh must not appear live: fresh=%v stale=%v incidents=%d err=%v", fresh, stale.Stale, len(stale.Incidents), err)
	}
	if got := svc.health(); got.FeedFresh {
		t.Fatal("expired cache must not report a fresh feed")
	}
}

func TestParseFeedCapsOutputAndRejectsMissingTimestamp(t *testing.T) {
	if _, err := parseFeed([]byte(`{"features":[]}`)); err == nil {
		t.Fatal("expected missing publication timestamp to fail")
	}
	features := make([]string, maxIncidents+4)
	for i := range features {
		features[i] = `{"id":1,"geometry":{"coordinates":[151,-33]},"properties":{}}`
	}
	body := `{"lastPublished":1797239372000,"features":[` + strings.Join(features, ",") + `]}`
	got, err := parseFeed([]byte(body))
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Incidents) != maxIncidents {
		t.Fatalf("expected %d incidents, got %d", maxIncidents, len(got.Incidents))
	}
}
