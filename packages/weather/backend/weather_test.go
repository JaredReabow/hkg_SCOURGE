// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

const forecastFixture = `{"utc_offset_seconds":39600,"current":{"time":"2026-12-15T12:00","temperature_2m":21.4,"relative_humidity_2m":61,"weather_code":3,"wind_speed_10m":17.2},"daily":{"time":["2026-12-15","2026-12-16","2026-12-17"],"temperature_2m_max":[24,25,22],"temperature_2m_min":[15,16,14],"precipitation_probability_max":[20,30,45]}}`

func testService(t *testing.T, handler http.Handler) (*weatherService, *httptest.Server) {
	t.Helper()
	server := httptest.NewServer(handler)
	svc := newWeatherService(server.Client())
	svc.endpoint = server.URL
	t.Cleanup(server.Close)
	return svc, server
}

func TestCoordinatesRejectInvalidAndOutOfRange(t *testing.T) {
	for _, query := range []string{"", "?lat=-33.8", "?lat=-33.8&lon=151&extra=x", "?lat=NaN&lon=151", "?lat=-33.8&lon=Inf", "?lat=-90.1&lon=151", "?lat=51.5&lon=180.1"} {
		r := httptest.NewRequest("GET", "/weather"+query, nil)
		if _, _, err := parseCoordinates(r); err == nil {
			t.Errorf("accepted invalid query %q", query)
		}
	}
	lat, lon, err := parseCoordinates(httptest.NewRequest("GET", "/weather?lat=51.5072&lon=-0.1276", nil))
	if err != nil || lat != 51.5072 || lon != -0.1276 {
		t.Fatalf("valid boundary coordinates rejected: %v", err)
	}
}

func TestServiceMapsAndCachesForecastForTenMinutes(t *testing.T) {
	calls := 0
	svc, _ := testService(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls++
		if r.URL.Query().Get("timezone") != "auto" || r.URL.Query().Get("forecast_days") != "3" {
			t.Errorf("unexpected upstream query: %s", r.URL.RawQuery)
		}
		fmt.Fprint(w, forecastFixture)
	}))
	now := time.Date(2026, 12, 15, 1, 0, 0, 0, time.UTC)
	svc.now = func() time.Time { return now }
	first, fresh := svc.weather(context.Background(), -33.8, 151.2)
	if !fresh || first.Stale || first.Current == nil || len(first.Daily) != 3 {
		t.Fatalf("bad first forecast: %+v", first)
	}
	if first.Current.WindKmh != 17.2 || first.Current.ObservationTime != "2026-12-15T12:00:00+11:00" || first.Daily[2].RainChancePct != 45 || first.Daily[0].Date != "2026-12-15" {
		t.Fatalf("bad mapped weather: %+v", first)
	}
	if !strings.Contains(first.Source, "Open-Meteo") || strings.Contains(first.Source, "Hyundai") {
		t.Fatalf("bad source attribution: %s", first.Source)
	}
	_, fresh = svc.weather(context.Background(), -33.8, 151.2)
	if !fresh || calls != 1 {
		t.Fatalf("fresh cache missed: fresh=%v calls=%d", fresh, calls)
	}
	now = now.Add(cacheTTL)
	_, fresh = svc.weather(context.Background(), -33.8, 151.2)
	if !fresh || calls != 2 {
		t.Fatalf("expired cache not refreshed: fresh=%v calls=%d", fresh, calls)
	}
}

func TestObservationTimeUsesOffsetAndRequiresValidOffset(t *testing.T) {
	negative := -5 * 60 * 60
	invalidOffsets := []*int{nil}
	tooLarge, withSeconds := 25*60*60, 30
	invalidOffsets = append(invalidOffsets, &tooLarge, &withSeconds)
	for _, tc := range []struct {
		name   string
		local  string
		offset *int
		want   string
	}{
		{name: "Sydney daylight offset", local: "2026-12-15T12:00", offset: intPointer(11 * 60 * 60), want: "2026-12-15T12:00:00+11:00"},
		{name: "negative offset", local: "2026-12-15T12:00", offset: &negative, want: "2026-12-15T12:00:00-05:00"},
		{name: "missing offset", local: "2026-12-15T12:00", offset: invalidOffsets[0], want: ""},
		{name: "out of range offset", local: "2026-12-15T12:00", offset: invalidOffsets[1], want: ""},
		{name: "sub-minute offset", local: "2026-12-15T12:00", offset: invalidOffsets[2], want: ""},
		{name: "malformed timestamp", local: "not-a-time", offset: intPointer(0), want: ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := observationTime(tc.local, tc.offset); got != tc.want {
				t.Fatalf("observationTime(%q, %v) = %q, want %q", tc.local, tc.offset, got, tc.want)
			}
		})
	}
}

func intPointer(value int) *int { return &value }

func TestUpstreamFailureIsExplicitAndStale(t *testing.T) {
	fail := false
	svc, _ := testService(t, http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		if fail {
			http.Error(w, "offline", http.StatusBadGateway)
			return
		}
		fmt.Fprint(w, forecastFixture)
	}))
	now := time.Now()
	svc.now = func() time.Time { return now }
	_, fresh := svc.weather(context.Background(), -33.8, 151.2)
	if !fresh {
		t.Fatal("initial fetch failed")
	}
	fail, now = true, now.Add(cacheTTL)
	stale, fresh := svc.weather(context.Background(), -33.8, 151.2)
	if fresh || !stale.Stale || stale.Error == "" || stale.Current == nil {
		t.Fatalf("failed refresh was not explicitly stale: %+v fresh=%v", stale, fresh)
	}
	missing, fresh := svc.weather(context.Background(), -34, 150)
	if fresh || !missing.Stale || missing.Current != nil || missing.Error == "" {
		t.Fatalf("uncached failure not unavailable: %+v", missing)
	}
}

func TestResponseBodyCap(t *testing.T) {
	svc, _ := testService(t, http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { fmt.Fprint(w, strings.Repeat("x", maxBodyBytes+1)) }))
	response, fresh := svc.weather(context.Background(), -33.8, 151.2)
	if fresh || !response.Stale || response.Current != nil {
		t.Fatalf("oversized body accepted: %+v", response)
	}
}

func TestPartialUpstreamPayloadIsUnavailable(t *testing.T) {
	svc, _ := testService(t, http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		fmt.Fprint(w, `{"current":{"time":"2026-12-15T12:00"},"daily":{"time":["2026-12-15"]}}`)
	}))
	response, fresh := svc.weather(context.Background(), -33.8, 151.2)
	if fresh || !response.Stale || response.Current != nil {
		t.Fatalf("partial payload presented as fresh: %+v", response)
	}
}

func TestCurrentFieldsMustBePresentAndNonNull(t *testing.T) {
	fields := []string{"temperature_2m", "relative_humidity_2m", "weather_code", "wind_speed_10m"}
	for _, field := range fields {
		for _, mode := range []string{"missing", "null"} {
			t.Run(field+"/"+mode, func(t *testing.T) {
				var payload map[string]any
				if err := json.Unmarshal([]byte(forecastFixture), &payload); err != nil {
					t.Fatal(err)
				}
				current := payload["current"].(map[string]any)
				if mode == "missing" {
					delete(current, field)
				} else {
					current[field] = nil
				}
				body, err := json.Marshal(payload)
				if err != nil {
					t.Fatal(err)
				}
				svc, _ := testService(t, http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
					fmt.Fprint(w, string(body))
				}))
				response, fresh := svc.weather(context.Background(), -33.8, 151.2)
				if fresh || !response.Stale || response.Current != nil {
					t.Fatalf("incomplete current payload accepted: %+v fresh=%v", response, fresh)
				}
			})
		}
	}
}

func TestStaleHTTPResponseReturnsReadableForecast(t *testing.T) {
	fail := false
	svc, _ := testService(t, http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		if fail {
			http.Error(w, "offline", http.StatusBadGateway)
			return
		}
		fmt.Fprint(w, forecastFixture)
	}))
	now := time.Now()
	svc.now = func() time.Time { return now }
	h := weatherHandler(svc)
	first := httptest.NewRecorder()
	h.ServeHTTP(first, httptest.NewRequest("GET", "/weather?lat=-33.8&lon=151.2", nil))
	if first.Code != http.StatusOK {
		t.Fatalf("initial request failed: %d %s", first.Code, first.Body.String())
	}
	fail, now = true, now.Add(cacheTTL)
	stale := httptest.NewRecorder()
	h.ServeHTTP(stale, httptest.NewRequest("GET", "/weather?lat=-33.8&lon=151.2", nil))
	if stale.Code != http.StatusOK {
		t.Fatalf("stale status = %d, want 200 for vendor Qt 5.4 XHR readability", stale.Code)
	}
	var response weatherResponse
	if err := json.Unmarshal(stale.Body.Bytes(), &response); err != nil {
		t.Fatal(err)
	}
	if !response.Stale || response.Current == nil || len(response.Daily) != 3 || response.Error == "" {
		t.Fatalf("stale HTTP body lost the forecast: %+v", response)
	}
	missing := httptest.NewRecorder()
	h.ServeHTTP(missing, httptest.NewRequest("GET", "/weather?lat=-34&lon=150", nil))
	if missing.Code != http.StatusServiceUnavailable {
		t.Fatalf("uncached failure status = %d, want 503", missing.Code)
	}
}

func TestListenerAddressIsIPv4LoopbackOnly(t *testing.T) {
	host, port, err := net.SplitHostPort(listenAddress)
	if err != nil || host != "127.0.0.1" || port != "48768" {
		t.Fatalf("listener must stay on IPv4 loopback: %q (%v)", listenAddress, err)
	}
}

func TestHTTPContractAndInvalidInputDoesNotFetch(t *testing.T) {
	calls := 0
	svc, _ := testService(t, http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { calls++; fmt.Fprint(w, forecastFixture) }))
	h := weatherHandler(svc)
	invalid := httptest.NewRecorder()
	h.ServeHTTP(invalid, httptest.NewRequest("GET", "/weather?lat=91&lon=0", nil))
	if invalid.Code != http.StatusBadRequest || calls != 0 {
		t.Fatalf("invalid input: status=%d upstream calls=%d", invalid.Code, calls)
	}
	health := httptest.NewRecorder()
	h.ServeHTTP(health, httptest.NewRequest("GET", "/health", nil))
	if health.Code != http.StatusOK || !strings.Contains(health.Body.String(), version) {
		t.Fatalf("health contract failed: %d %s", health.Code, health.Body.String())
	}
}

func TestControlRoutesAreNotServed(t *testing.T) {
	svc, _ := testService(t, http.NotFoundHandler())
	h := weatherHandler(svc)
	for _, test := range []struct {
		method string
		path   string
	}{
		{http.MethodGet, "/control/session"},
		{http.MethodPost, "/control/session"},
		{http.MethodPost, "/control/action"},
		{http.MethodGet, "/control/next?session=test"},
		{http.MethodPost, "/control/ack"},
	} {
		response := httptest.NewRecorder()
		h.ServeHTTP(response, httptest.NewRequest(test.method, test.path, nil))
		if response.Code != http.StatusNotFound {
			t.Fatalf("%s %s status = %d, want 404", test.method, test.path, response.Code)
		}
	}
}
