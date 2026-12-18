// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

const validGPSDiag = `s "Ver=,Date=2026/12/17,Time=21:25:46,of_Satellite=23,GPS_Stat=3D Fix"`

var gpsTestTime = time.Date(2026, 12, 17, 21, 25, 53, 0, time.UTC)

func TestVehicleLocationParsesAndSelectsSupportedRegions(t *testing.T) {
	for _, tc := range []struct {
		raw, region string
	}{
		{"151.2,-33.8", "nsw"}, {"147.3,-32.2", "nsw"}, {"-0.12,51.5", "london"},
		{"144.96,-37.81", ""}, {"153.0,-27.5", ""}, {"-0.42,51.9", ""}, {"2.35,48.86", ""},
	} {
		payload := []byte(tc.raw)
		out := fmt.Sprintf("ay %d %s", len(payload), strings.Join(byteWords(payload), " "))
		methods := []string{}
		got := readVehicleLocation(context.Background(), func(ctx context.Context, bin string, args ...string) ([]byte, error) {
			if bin != "/usr/bin/busctl" || len(args) != 6 || args[0] != "call" || args[1] != "--system" ||
				args[2] != locationBusName || args[3] != locationObject || args[4] != locationBusName {
				t.Fatalf("unexpected command %s %v", bin, args)
			}
			if _, ok := ctx.Deadline(); !ok {
				t.Fatal("location subprocess lacks a deadline")
			}
			methods = append(methods, args[5])
			if args[5] == "GetGPSDiag" {
				return []byte(validGPSDiag), nil
			}
			return []byte(out), nil
		}, gpsTestTime)
		if strings.Join(methods, ",") != "GetGPSDiag,GetCurrentPosition" {
			t.Fatalf("unexpected method calls: %v", methods)
		}
		if !got.Available || got.Region != tc.region || got.Supported != (tc.region != "") {
			t.Fatalf("%s: %+v", tc.raw, got)
		}
		encoded, err := json.Marshal(got)
		if err != nil || strings.ContainsAny(string(encoded), "0123456789") {
			t.Fatalf("response exposed position or failed encoding: %s %v", encoded, err)
		}
	}
}

func TestVehicleLocationRejectsBadFixBeforeReadingPosition(t *testing.T) {
	for _, diag := range []string{
		"i 0",
		strings.Replace(validGPSDiag, "3D Fix", "No Fix", 1),
		strings.Replace(validGPSDiag, "21:25:46", "21:20:46", 1),
		strings.Replace(validGPSDiag, "21:25:46", "21:26:46", 1),
		strings.Replace(validGPSDiag, "Date=", "Other=", 1),
		strings.Replace(validGPSDiag, "GPS_Stat=", "GPS_Stat=No Fix,GPS_Stat=", 1),
	} {
		got := readVehicleLocation(context.Background(), func(_ context.Context, _ string, args ...string) ([]byte, error) {
			if args[5] != "GetGPSDiag" {
				t.Fatal("read position after failed diagnostic")
			}
			return []byte(diag), nil
		}, gpsTestTime)
		if got.Available || got.Supported {
			t.Fatalf("accepted bad diagnostic %q: %+v", diag, got)
		}
	}
}

func byteWords(data []byte) []string {
	words := make([]string, len(data))
	for i, b := range data {
		words[i] = fmt.Sprint(b)
	}
	return words
}

func TestVehicleLocationFailsClosed(t *testing.T) {
	for _, out := range []string{"i 0", "ay 3 49 50 51", "ay 12 57 57 57 44 48 44 48 46 49 44 50 48", "ay 4 49 44 50"} {
		got := readVehicleLocation(context.Background(), func(_ context.Context, _ string, args ...string) ([]byte, error) {
			if args[5] == "GetGPSDiag" {
				return []byte(validGPSDiag), nil
			}
			return []byte(out), nil
		}, gpsTestTime)
		if got.Available || got.Supported {
			t.Fatalf("accepted bad position %q: %+v", out, got)
		}
	}
	got := readVehicleLocation(context.Background(), func(context.Context, string, ...string) ([]byte, error) { return nil, fmt.Errorf("no D-Bus service") }, gpsTestTime)
	if got.Available {
		t.Fatal("accepted unavailable GPS")
	}
}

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

const londonFixture = `[
  {"id":"TIMS-1","category":"Works","location":"<b>A40</b> &amp; Westway","currentUpdate":"Expect delays","lastModifiedTime":"2026-12-17T07:16:34Z","geography":{"type":"Point","coordinates":[-0.17,51.52]}},
  {"id":"outside","lastModifiedTime":"2026-12-16T07:16:34Z","geography":{"type":"Point","coordinates":[151.2,-33.8]}}
]`

func TestLondonParser(t *testing.T) {
	got, err := parseLondonFeed([]byte("\xef\xbb\xbf" + londonFixture))
	if err != nil || len(got.Incidents) != 1 || got.LastPublished != "2026-12-17T07:16:34Z" {
		t.Fatalf("unexpected London feed: %+v, %v", got, err)
	}
	if i := got.Incidents[0]; i.ID != "TIMS-1" || i.Title != "A40 & Westway" || i.Latitude != 51.52 || i.Longitude != -0.17 {
		t.Fatalf("unexpected London disruption: %+v", i)
	}
	for _, invalid := range []string{"null", "{}", "[] trailing"} {
		if _, err := parseLondonFeed([]byte(invalid)); err == nil {
			t.Errorf("accepted invalid TfL feed %q", invalid)
		}
	}
	empty, err := parseLondonFeed([]byte("[]"))
	if err != nil || empty.Incidents == nil || len(empty.Incidents) != 0 || empty.LastPublished != "" {
		t.Fatalf("unexpected empty feed: %+v, %v", empty, err)
	}
}

func TestLocationRoutesIsolateCachesAndBoundLondonFailures(t *testing.T) {
	var londonCalls atomic.Int32
	upstream := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/london" {
			if londonCalls.Add(1) > 1 {
				http.Error(w, "unavailable", http.StatusServiceUnavailable)
				return
			}
			fmt.Fprint(w, londonFixture)
			return
		}
		fmt.Fprint(w, fixture)
	}))
	defer upstream.Close()

	now := time.Now()
	newService := func(path string) *trafficService {
		t.Helper()
		service, err := newTrafficService(upstream.URL + path)
		if err != nil {
			t.Fatal(err)
		}
		service.client = upstream.Client()
		service.now = func() time.Time { return now }
		return service
	}
	nsw, london := newService("/nsw"), newService("/london")
	london.parse = parseLondonFeed
	london.retryInterval = cacheTTL
	mux := trafficMux(nsw, london)

	check := func(query string, status int, bodyContains string) {
		t.Helper()
		rec := httptest.NewRecorder()
		mux.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/incidents"+query, nil))
		if rec.Code != status || !strings.Contains(rec.Body.String(), bodyContains) {
			t.Fatalf("%q got HTTP %d and body %s", query, rec.Code, rec.Body)
		}
	}
	check("", 200, "Transport for NSW Live Traffic")
	check("?location=london", 200, "Transport for London")
	check("?location=nsw", 200, "Transport for NSW Live Traffic")
	check("?location=london", 200, "TIMS-1")
	check("?location=uk", 400, "location must be nsw or london")
	now = now.Add(cacheTTL)
	check("?location=london", 503, `"stale":true`)
	check("?location=london", 503, `"incidents":[]`)
	check("", 200, "Transport for NSW Live Traffic")
	if got := londonCalls.Load(); got != 2 {
		t.Fatalf("expected one successful and one failed TfL request, got %d", got)
	}
}
