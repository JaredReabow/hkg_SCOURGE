// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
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
		{"142.1,-34.2", ""}, {"144.96,-37.81", ""}, {"153.0,-27.5", ""},
		{"-0.42,51.9", ""}, {"2.35,48.86", ""},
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
		`s "`,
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

type roundTripFunc func(*http.Request) (*http.Response, error)

func (f roundTripFunc) RoundTrip(request *http.Request) (*http.Response, error) {
	return f(request)
}

// newFixtureTrafficService is the test-only source path for loopback TLS
// servers. Production entry points still require a per-feed host check.
func newFixtureTrafficService(t *testing.T, source string) *trafficService {
	t.Helper()
	policy, err := newEgressPolicy(defaultEgressInterface)
	if err != nil {
		t.Fatal(err)
	}
	service, err := newTrafficServiceWithSourceCheck(source, "", policy, func(*url.URL) error { return nil })
	if err != nil {
		t.Fatal(err)
	}
	return service
}

func TestTrafficSourceHostAllowlist(t *testing.T) {
	policy := &egressPolicy{iface: defaultEgressInterface}
	for _, source := range []string{
		defaultSourceURL,
		"https://DATA.LIVETRAFFIC.COM/traffic/alternate?fixture=1",
	} {
		if _, err := newTrafficServiceWithEgress(source, policy); err != nil {
			t.Errorf("NSW source %q rejected: %v", source, err)
		}
	}
	for _, source := range []string{
		tflSourceURL,
		"https://API.TFL.GOV.UK/Road/alternate?fixture=1",
	} {
		if _, err := newLondonTrafficServiceWithEgress(source, policy); err != nil {
			t.Errorf("London source %q rejected: %v", source, err)
		}
	}
	for _, source := range []string{
		"https://example.com/feed",
		"https://data.livetraffic.com.example/feed",
		"https://api.tfl.gov.uk.example/feed",
		"https://data.livetraffic.com./feed",
		"https://data.livetraffic.com:8443/feed",
		"https://127.0.0.1/feed",
		"https://[::1]/feed",
		"http://data.livetraffic.com/feed",
		"https://user@data.livetraffic.com/feed",
	} {
		if _, err := newTrafficServiceWithEgress(source, policy); err == nil {
			t.Errorf("NSW feed accepted non-allowlisted source %q", source)
		}
		if _, err := newLondonTrafficServiceWithEgress(source, policy); err == nil {
			t.Errorf("London feed accepted non-allowlisted source %q", source)
		}
	}
	if _, err := newTrafficServiceWithEgress(tflSourceURL, policy); err == nil {
		t.Fatal("NSW feed accepted the TfL host")
	}
	if _, err := newLondonTrafficServiceWithEgress(defaultSourceURL, policy); err == nil {
		t.Fatal("London feed accepted the NSW host")
	}
}

func TestServiceInFlightCancellationDoesNotArmRetryGate(t *testing.T) {
	var calls atomic.Int32
	started := make(chan struct{})
	svc, err := newTrafficService("https://data.livetraffic.com/feed")
	if err != nil {
		t.Fatal(err)
	}
	svc.client = &http.Client{Transport: roundTripFunc(func(request *http.Request) (*http.Response, error) {
		if calls.Add(1) == 1 {
			close(started)
			<-request.Context().Done()
			return nil, request.Context().Err()
		}
		return &http.Response{
			StatusCode: http.StatusOK,
			Header:     make(http.Header),
			Body:       io.NopCloser(strings.NewReader(fixture)),
		}, nil
	})}
	ctx, cancel := context.WithCancel(context.Background())
	result := make(chan error, 1)
	go func() {
		_, _, callErr := svc.incidents(ctx)
		result <- callErr
	}()
	<-started
	cancel()
	if err := <-result; !errors.Is(err, context.Canceled) {
		t.Fatalf("cancelled in-flight fetch returned %v", err)
	}
	got, fresh, err := svc.incidents(context.Background())
	if err != nil || !fresh || got.Stale || calls.Load() != 2 {
		t.Fatalf("cancelled fetch must not arm retry gate: fresh=%v stale=%v calls=%d err=%v", fresh, got.Stale, calls.Load(), err)
	}
}

func TestParseFeedSkipsNonPointGeometryAndRejectsTrailingJSON(t *testing.T) {
	body := `{"lastPublished":1797239372000,"features":[` +
		`{"id":1,"geometry":{"type":"Polygon","coordinates":[[[151,-33],[152,-33],[152,-34],[151,-33]]]},"properties":{}},` +
		`{"id":2,"geometry":{"type":"Point","coordinates":[151.2,-33.8]},"properties":{}}]}`
	got, err := parseFeed([]byte(body))
	if err != nil || len(got.Incidents) != 1 || got.Incidents[0].ID != "2" {
		t.Fatalf("Polygon feature should be skipped without failing the feed: %+v, %v", got, err)
	}
	if _, err := parseFeed([]byte(`{"lastPublished":1797239372000,"features":[]} {}`)); err == nil {
		t.Fatal("expected trailing JSON to be rejected")
	}
}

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
	var fail atomic.Bool
	var calls atomic.Int32
	server := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		calls.Add(1)
		if fail.Load() {
			http.Error(w, "upstream failure", http.StatusBadGateway)
			return
		}
		w.Header().Set("Content-Type", "application/geo+json")
		_, _ = fmt.Fprint(w, fixture)
	}))
	defer server.Close()

	svc := newFixtureTrafficService(t, server.URL)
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
	fail.Store(true)
	now = now.Add(cacheTTL)
	stale, fresh, err := svc.incidents(context.Background())
	if err == nil || fresh || !stale.Stale || len(stale.Incidents) != 0 {
		t.Fatalf("failed refresh must not appear live: fresh=%v stale=%v incidents=%d err=%v", fresh, stale.Stale, len(stale.Incidents), err)
	}
	callsAfterFailure := calls.Load()
	if _, fresh, err = svc.incidents(context.Background()); err != nil || fresh || calls.Load() != callsAfterFailure {
		t.Fatalf("retry gate should throttle immediate NSW retry: fresh=%v calls=%d/%d err=%v", fresh, calls.Load(), callsAfterFailure, err)
	}
	if got := svc.health(); got.FeedFresh {
		t.Fatal("expired cache must not report a fresh feed")
	}
}

func TestServiceWaitHonoursRequestCancellation(t *testing.T) {
	svc, err := newTrafficService("https://data.livetraffic.com/feed")
	if err != nil {
		t.Fatal(err)
	}
	// Simulate another request holding the refresh slot.
	svc.refresh <- struct{}{}
	ctx, cancel := context.WithCancel(context.Background())
	result := make(chan error, 1)
	go func() {
		_, _, callErr := svc.incidents(ctx)
		result <- callErr
	}()
	time.Sleep(20 * time.Millisecond)
	cancel()
	select {
	case err := <-result:
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("cancelled waiter returned %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("cancelled waiter did not stop while refresh slot was held")
	}
	<-svc.refresh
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
  {"id":"outside","lastModifiedTime":"2026-12-18T07:16:34Z","geography":{"type":"Point","coordinates":[151.2,-33.8]}}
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
		service := newFixtureTrafficService(t, upstream.URL+path)
		service.client = upstream.Client()
		service.now = func() time.Time { return now }
		return service
	}
	nsw, london := newService("/nsw"), newService("/london")
	london.parse = parseLondonFeed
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

func TestEgressPolicyValidation(t *testing.T) {
	defaultPolicy, err := newEgressPolicy("")
	if err != nil || defaultPolicy.Interface() != defaultEgressInterface {
		t.Fatalf("default egress policy = %+v, %v", defaultPolicy, err)
	}
	for _, name := range []string{"rmnet_usb0", "rmnet0", "wwan0", "ppp0", "lo", "eth0", "br0", "USB0", "Wlan0", "BNEP0", "bnep", "bnepX", "bad name", "interface-name-too-long"} {
		if _, err := newEgressPolicy(name); err == nil {
			t.Errorf("accepted disallowed egress interface %q", name)
		}
	}
	for _, name := range []string{"usb0", "wlan0", "wlan1", "bnep0", "bnep12"} {
		if _, err := newEgressPolicy(name); err != nil {
			t.Errorf("rejected approved interface %q: %v", name, err)
		}
	}
}

func TestEgressPolicyMissingInterfaceFailsClosed(t *testing.T) {
	policy := &egressPolicy{iface: "scoNoSuch0"}
	if err := policy.ready(); !errors.Is(err, errEgressUnavailable) {
		t.Fatalf("missing interface should fail with errEgressUnavailable, got %v", err)
	}
	svc, err := newTrafficServiceWithEgress(defaultSourceURL, policy)
	if err != nil {
		t.Fatal(err)
	}
	london, err := newLondonTrafficServiceWithEgress(tflSourceURL, policy)
	if err != nil {
		t.Fatal(err)
	}
	london.parse = parseLondonFeed
	mux := trafficMux(svc, london)
	for attempt := 0; attempt < 2; attempt++ {
		rec := httptest.NewRecorder()
		mux.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/incidents", nil))
		if rec.Code != http.StatusServiceUnavailable || !strings.Contains(rec.Body.String(), egressUnavailableMessage) {
			t.Fatalf("missing egress interface should return 503 with policy message on attempt %d: %d %s", attempt+1, rec.Code, rec.Body.String())
		}
	}
}

func TestEgressPolicyInstallsSocketBinding(t *testing.T) {
	policy, err := newEgressPolicy("usb0")
	if err != nil {
		t.Fatal(err)
	}
	if policy.dialer().Control == nil {
		t.Fatal("egress dialer does not install the interface-binding control hook")
	}
}

func TestEgressClientDisablesProxyAndRestrictsRedirects(t *testing.T) {
	policy, err := newEgressPolicy("usb0")
	if err != nil {
		t.Fatal(err)
	}
	client := policy.client()
	transport, ok := client.Transport.(*http.Transport)
	if !ok || transport.Proxy != nil {
		t.Fatal("egress client must use a transport with Proxy disabled")
	}
	first, _ := http.NewRequest(http.MethodGet, "https://data.livetraffic.com/feed", nil)
	sameHost, _ := http.NewRequest(http.MethodGet, "https://data.livetraffic.com/other", nil)
	if err := client.CheckRedirect(sameHost, []*http.Request{first}); err != nil {
		t.Fatalf("same-host HTTPS redirect rejected: %v", err)
	}
	crossHost, _ := http.NewRequest(http.MethodGet, "https://example.com/other", nil)
	if err := client.CheckRedirect(crossHost, []*http.Request{first}); err == nil {
		t.Fatal("cross-host redirect was not rejected")
	}
	downgrade, _ := http.NewRequest(http.MethodGet, "http://data.livetraffic.com/other", nil)
	if err := client.CheckRedirect(downgrade, []*http.Request{first}); err == nil {
		t.Fatal("HTTP downgrade redirect was not rejected")
	}
	otherPort, _ := http.NewRequest(http.MethodGet, "https://data.livetraffic.com:8443/other", nil)
	if err := client.CheckRedirect(otherPort, []*http.Request{first}); err == nil {
		t.Fatal("same-host different-port redirect was not rejected")
	}
	withUser, _ := http.NewRequest(http.MethodGet, "https://user@data.livetraffic.com/other", nil)
	if err := client.CheckRedirect(withUser, []*http.Request{first}); err == nil {
		t.Fatal("redirect with userinfo was not rejected")
	}
}
