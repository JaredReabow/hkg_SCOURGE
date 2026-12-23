// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"
)

type testConnectProxy struct {
	addr        string
	listener    net.Listener
	status      int
	authorities chan string
}

func startTestConnectProxy(t *testing.T, status int) *testConnectProxy {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	proxy := &testConnectProxy{
		addr:        listener.Addr().String(),
		listener:    listener,
		status:      status,
		authorities: make(chan string, 32),
	}
	t.Cleanup(func() { _ = listener.Close() })
	go proxy.accept()
	return proxy
}

func (p *testConnectProxy) accept() {
	for {
		conn, err := p.listener.Accept()
		if err != nil {
			return
		}
		go p.serve(conn)
	}
}

func (p *testConnectProxy) serve(conn net.Conn) {
	defer conn.Close()
	reader := bufio.NewReader(conn)
	req, err := http.ReadRequest(reader)
	if err != nil {
		return
	}
	if req.Method != http.MethodConnect {
		writeTestConnectStatus(conn, http.StatusMethodNotAllowed)
		return
	}
	authority := req.Host
	if authority == "" {
		authority = req.URL.Host
	}
	select {
	case p.authorities <- authority:
	default:
	}
	if p.status != http.StatusOK {
		writeTestConnectStatus(conn, p.status)
		return
	}
	upstream, err := net.DialTimeout("tcp", authority, 2*time.Second)
	if err != nil {
		writeTestConnectStatus(conn, http.StatusServiceUnavailable)
		return
	}
	defer upstream.Close()
	if _, err := fmt.Fprint(conn, "HTTP/1.1 200 Connection Established\r\n\r\n"); err != nil {
		return
	}
	go func() { _, _ = io.Copy(upstream, reader) }()
	_, _ = io.Copy(conn, upstream)
}

func writeTestConnectStatus(conn net.Conn, status int) {
	_, _ = fmt.Fprintf(conn, "HTTP/1.1 %d %s\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", status, http.StatusText(status))
}

func (p *testConnectProxy) nextAuthority(t *testing.T) string {
	t.Helper()
	select {
	case authority := <-p.authorities:
		return authority
	case <-time.After(3 * time.Second):
		t.Fatal("timed out waiting for a CONNECT request")
		return ""
	}
}

func startTestProxyStatus(t *testing.T, ready bool) string {
	t.Helper()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/status" {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		_, _ = fmt.Fprintf(w, "{\"ready\":%t,\"route_ready\":%t,\"selected_interface\":\"usb0\"}\n", ready, ready)
	}))
	t.Cleanup(server.Close)
	return strings.TrimPrefix(server.URL, "http://")
}

func newFixtureEgressProxy(t *testing.T, upstream *httptest.Server, connectStatus int) (*egressProxy, *testConnectProxy) {
	t.Helper()
	connect := startTestConnectProxy(t, connectStatus)
	proxy, err := newEgressProxy(connect.addr, startTestProxyStatus(t, true))
	if err != nil {
		t.Fatal(err)
	}
	proxy.allowTestTargets = true
	transport, ok := upstream.Client().Transport.(*http.Transport)
	if !ok || transport.TLSClientConfig == nil {
		t.Fatal("fixture upstream does not expose its test root CAs")
	}
	proxy.tlsConfig = transport.TLSClientConfig.Clone()
	return proxy, connect
}

func closedLoopbackEndpoint(t *testing.T) string {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	addr := listener.Addr().String()
	if err := listener.Close(); err != nil {
		t.Fatal(err)
	}
	return addr
}

func TestEgressProxyEndpointValidation(t *testing.T) {
	proxy, err := newEgressProxy("", "")
	if err != nil {
		t.Fatal(err)
	}
	if proxy.Addr() != defaultProxyAddr || proxy.StatusAddr() != defaultProxyStatusAddr {
		t.Fatalf("unexpected defaults: %q %q", proxy.Addr(), proxy.StatusAddr())
	}
	trimmed, err := newEgressProxy(" 127.0.0.1:18080 ", " 127.0.0.1:18081 ")
	if err != nil || trimmed.Addr() != defaultProxyAddr || trimmed.StatusAddr() != defaultProxyStatusAddr {
		t.Fatalf("surrounding whitespace was not normalized: %+v, %v", trimmed, err)
	}
	for _, raw := range []string{
		"localhost:18080", "0.0.0.0:18080", "192.0.2.1:18080", "[::1]:18080",
		"[::ffff:127.0.0.1]:18080", "127.0.0.1", "127.0.0.1:0", "127.0.0.1:65536",
		"127.0.0.1:http", "127.0.0.1:18080:18081", "user@127.0.0.1:18080",
	} {
		if _, err := newEgressProxy(raw, defaultProxyStatusAddr); err == nil {
			t.Errorf("accepted invalid proxy address %q", raw)
		}
		if _, err := newEgressProxy(defaultProxyAddr, raw); err == nil {
			t.Errorf("accepted invalid status address %q", raw)
		}
	}
}

func TestEgressProxyRefusesDirectAndUnapprovedDials(t *testing.T) {
	proxy, err := newEgressProxy("", "")
	if err != nil {
		t.Fatal(err)
	}
	client := proxy.client()
	transport, ok := client.Transport.(*http.Transport)
	if !ok || transport.Proxy != nil || transport.DialTLSContext == nil || transport.DialContext == nil {
		t.Fatalf("unexpected egress transport: %#v", client.Transport)
	}
	if _, err := transport.DialContext(context.Background(), "tcp", "192.0.2.1:443"); !errors.Is(err, errEgressUnavailable) {
		t.Fatalf("direct dial was not fail-closed: %v", err)
	}
	for _, address := range []string{"example.com:443", "data.livetraffic.com:8443", "127.0.0.1:443"} {
		if _, err := proxy.dialTLS(context.Background(), "tcp", address); err == nil {
			t.Errorf("accepted unapproved upstream %q", address)
		}
	}
}

func TestEgressClientRestrictsRedirects(t *testing.T) {
	proxy, err := newEgressProxy("", "")
	if err != nil {
		t.Fatal(err)
	}
	client := proxy.client()
	first, _ := http.NewRequest(http.MethodGet, "https://data.livetraffic.com/feed", nil)
	sameHost, _ := http.NewRequest(http.MethodGet, "https://data.livetraffic.com/other", nil)
	if err := client.CheckRedirect(sameHost, []*http.Request{first}); err != nil {
		t.Fatalf("same-host HTTPS redirect rejected: %v", err)
	}
	for _, target := range []string{
		"https://example.com/other",
		"http://data.livetraffic.com/other",
		"https://data.livetraffic.com:8443/other",
		"https://user@data.livetraffic.com/other",
	} {
		req, _ := http.NewRequest(http.MethodGet, target, nil)
		if err := client.CheckRedirect(req, []*http.Request{first}); err == nil {
			t.Errorf("redirect to %q was not rejected", target)
		}
	}
}

func TestEgressProxyConnectStatusAndFetch(t *testing.T) {
	t.Setenv("HTTP_PROXY", "http://127.0.0.1:1")
	t.Setenv("HTTPS_PROXY", "http://127.0.0.1:1")
	t.Setenv("ALL_PROXY", "http://127.0.0.1:1")
	t.Setenv("NO_PROXY", "")
	t.Setenv("http_proxy", "http://127.0.0.1:1")
	t.Setenv("https_proxy", "http://127.0.0.1:1")
	t.Setenv("all_proxy", "http://127.0.0.1:1")
	t.Setenv("no_proxy", "")
	upstream := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/geo+json")
		_, _ = fmt.Fprint(w, fixture)
	}))
	defer upstream.Close()
	proxy, connect := newFixtureEgressProxy(t, upstream, http.StatusOK)
	service, err := newTrafficServiceWithSourceCheck(upstream.URL, "", proxy, func(*url.URL) error { return nil })
	if err != nil {
		t.Fatal(err)
	}
	response, fresh, err := service.incidents(context.Background())
	if err != nil || !fresh || response.Stale || len(response.Incidents) != 1 {
		t.Fatalf("proxied fetch failed: fresh=%v response=%+v err=%v", fresh, response, err)
	}
	if authority := connect.nextAuthority(t); authority != strings.TrimPrefix(upstream.URL, "https://") {
		t.Fatalf("CONNECT authority = %q, want %q", authority, strings.TrimPrefix(upstream.URL, "https://"))
	}
	health := service.health(context.Background())
	if !health.FeedFresh || !health.EgressReady || !health.EgressRouteReady || health.EgressInterface != "usb0" || health.EgressProxy != proxy.Addr() {
		t.Fatalf("unexpected health: %+v", health)
	}
}

func TestEgressProxyUnavailableFailsClosed(t *testing.T) {
	proxy, err := newEgressProxy(closedLoopbackEndpoint(t), closedLoopbackEndpoint(t))
	if err != nil {
		t.Fatal(err)
	}
	proxy.allowTestTargets = true
	source := "https://" + closedLoopbackEndpoint(t) + "/feed"
	newService := func() *trafficService {
		t.Helper()
		service, err := newTrafficServiceWithSourceCheck(source, "", proxy, func(*url.URL) error { return nil })
		if err != nil {
			t.Fatal(err)
		}
		return service
	}
	nsw := newService()
	london := newService()
	london.parse = parseLondonFeed
	mux := trafficMux(nsw, london)
	for attempt := 0; attempt < 2; attempt++ {
		recorder := httptest.NewRecorder()
		mux.ServeHTTP(recorder, httptest.NewRequest(http.MethodGet, "/incidents", nil))
		if recorder.Code != http.StatusServiceUnavailable || !strings.Contains(recorder.Body.String(), egressUnavailableMessage) {
			t.Fatalf("attempt %d: expected distinct 503, got %d %s", attempt+1, recorder.Code, recorder.Body.String())
		}
	}
	health := nsw.health(context.Background())
	if health.EgressReady || health.EgressProxy != proxy.Addr() {
		t.Fatalf("unexpected unavailable health: %+v", health)
	}
}

func TestEgressProxyConnectRefusalFailsClosed(t *testing.T) {
	upstream := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = fmt.Fprint(w, fixture)
	}))
	defer upstream.Close()
	proxy, connect := newFixtureEgressProxy(t, upstream, http.StatusServiceUnavailable)
	service, err := newTrafficServiceWithSourceCheck(upstream.URL, "", proxy, func(*url.URL) error { return nil })
	if err != nil {
		t.Fatal(err)
	}
	response, fresh, err := service.incidents(context.Background())
	if !errors.Is(err, errEgressUnavailable) || fresh || response.Error != egressUnavailableMessage {
		t.Fatalf("CONNECT refusal was not classified: fresh=%v response=%+v err=%v", fresh, response, err)
	}
	if authority := connect.nextAuthority(t); authority != strings.TrimPrefix(upstream.URL, "https://") {
		t.Fatalf("CONNECT authority = %q", authority)
	}
}

func TestReadConnectResponseValidation(t *testing.T) {
	for _, test := range []struct {
		name     string
		response string
		wantErr  bool
	}{
		{name: "success", response: "HTTP/1.1 200 Connection Established\r\n\r\n"},
		{name: "refused", response: "HTTP/1.1 503 Service Unavailable\r\n\r\n", wantErr: true},
		{name: "malformed", response: "not-http\r\n\r\n", wantErr: true},
		{name: "oversize", response: strings.Repeat("x", maxConnectResponseBytes+1), wantErr: true},
	} {
		t.Run(test.name, func(t *testing.T) {
			server, client := net.Pipe()
			defer server.Close()
			go func() {
				_, _ = io.WriteString(client, test.response)
				_ = client.Close()
			}()
			err := readConnectResponse(server)
			if test.wantErr && !errors.Is(err, errEgressUnavailable) {
				t.Fatalf("expected fail-closed error, got %v", err)
			}
			if !test.wantErr && err != nil {
				t.Fatalf("valid CONNECT response rejected: %v", err)
			}
		})
	}
}
