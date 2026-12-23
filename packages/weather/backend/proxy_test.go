// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestWeatherProxyAddressValidation(t *testing.T) {
	for _, raw := range []string{"127.0.0.1:18080", "127.0.0.2:1"} {
		proxyURL, err := weatherProxyURL(raw)
		if err != nil {
			t.Fatalf("valid proxy address %q rejected: %v", raw, err)
		}
		if got, want := proxyURL.String(), "http://"+raw; got != want {
			t.Fatalf("proxy URL for %q = %q, want %q", raw, got, want)
		}
	}
	for _, raw := range []string{
		"", "localhost:18080", "192.0.2.1:18080", "203.0.113.5:18080",
		"127.0.0.1", "127.0.0.1:0", "127.0.0.1:99999",
		"user@127.0.0.1:18080", "http://127.0.0.1:18080", "[::1]:18080",
		"127.0.0.1:18080 ", "127.0.0.001:18080",
	} {
		if _, err := weatherProxyURL(raw); err == nil {
			t.Errorf("accepted invalid proxy address %q", raw)
		}
	}
}

func TestWeatherHTTPClientUsesExplicitLoopbackProxy(t *testing.T) {
	t.Setenv("HTTP_PROXY", "http://192.0.2.10:9999")
	t.Setenv("HTTPS_PROXY", "http://192.0.2.11:9999")
	t.Setenv("ALL_PROXY", "http://192.0.2.12:9999")
	t.Setenv("NO_PROXY", "*")
	client, err := newWeatherHTTPClient(proxyAddress)
	if err != nil {
		t.Fatal(err)
	}
	if client.Timeout != fetchTimeout {
		t.Fatalf("timeout = %s, want %s", client.Timeout, fetchTimeout)
	}
	if client.CheckRedirect == nil {
		t.Fatal("redirects must be refused")
	}
	transport, ok := client.Transport.(*http.Transport)
	if !ok {
		t.Fatalf("transport type = %T, want *http.Transport", client.Transport)
	}
	if transport.Proxy == nil {
		t.Fatal("explicit loopback proxy is not configured")
	}
	req, err := http.NewRequest(http.MethodGet, forecastURL, nil)
	if err != nil {
		t.Fatal(err)
	}
	got, err := transport.Proxy(req)
	if err != nil {
		t.Fatal(err)
	}
	if got == nil || got.String() != "http://"+proxyAddress {
		t.Fatalf("proxy URL = %v, want http://%s (ambient proxy environment must be ignored)", got, proxyAddress)
	}
	if transport.DialContext == nil {
		t.Fatal("guarded DialContext is missing")
	}
}

func TestWeatherHTTPClientDoesNotFallBackToDirectConnection(t *testing.T) {
	var directCalls atomic.Int32
	direct := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		directCalls.Add(1)
		http.Error(w, "should not be reached", http.StatusInternalServerError)
	}))
	defer direct.Close()
	proxyListener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	proxyAddr := proxyListener.Addr().String()
	if err := proxyListener.Close(); err != nil {
		t.Fatal(err)
	}
	client, err := newWeatherHTTPClient(proxyAddr)
	if err != nil {
		t.Fatal(err)
	}
	response, err := client.Get(direct.URL)
	if err == nil {
		response.Body.Close()
		t.Fatal("request succeeded without an available proxy")
	}
	if directCalls.Load() != 0 {
		t.Fatal("request reached the direct target instead of failing closed")
	}
}

func TestWeatherServiceFetchesThroughProxy(t *testing.T) {
	var proxyCalls atomic.Int32
	requestHost := make(chan string, 1)
	proxy := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		proxyCalls.Add(1)
		select {
		case requestHost <- r.URL.Host:
		default:
		}
		if r.Method != http.MethodGet || r.URL.Host != "forecast.test" {
			http.Error(w, "unexpected proxy request", http.StatusBadRequest)
			return
		}
		if r.URL.Query().Get("timezone") != "auto" || r.URL.Query().Get("forecast_days") != "3" {
			http.Error(w, "unexpected forecast query", http.StatusBadRequest)
			return
		}
		fmt.Fprint(w, forecastFixture)
	}))
	defer proxy.Close()
	proxyAddr := strings.TrimPrefix(proxy.URL, "http://")
	client, err := newWeatherHTTPClient(proxyAddr)
	if err != nil {
		t.Fatal(err)
	}
	svc := newWeatherService(client)
	svc.endpoint = "http://forecast.test/v1/forecast"
	response, fresh := svc.weather(context.Background(), -33.8, 151.2)
	if !fresh || response.Stale || response.Current == nil || len(response.Daily) != 3 {
		t.Fatalf("bad proxied forecast: %+v", response)
	}
	if proxyCalls.Load() != 1 {
		t.Fatalf("proxy calls = %d, want 1", proxyCalls.Load())
	}
	if got := <-requestHost; got != "forecast.test" {
		t.Fatalf("proxy target host = %q, want forecast.test", got)
	}
}

func TestWeatherHTTPClientUsesConnectForHTTPS(t *testing.T) {
	methods := make(chan string, 1)
	hosts := make(chan string, 1)
	proxy := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		methods <- r.Method
		hosts <- r.Host
		http.Error(w, "proxy unavailable", http.StatusServiceUnavailable)
	}))
	defer proxy.Close()
	client, err := newWeatherHTTPClient(strings.TrimPrefix(proxy.URL, "http://"))
	if err != nil {
		t.Fatal(err)
	}
	response, err := client.Get(forecastURL)
	if err == nil {
		response.Body.Close()
		t.Fatal("request succeeded despite proxy refusal")
	}
	select {
	case method := <-methods:
		if method != http.MethodConnect {
			t.Fatalf("proxy method = %q, want CONNECT", method)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("proxy received no request")
	}
	select {
	case host := <-hosts:
		if host != "api.open-meteo.com:443" {
			t.Fatalf("proxy CONNECT host = %q, want api.open-meteo.com:443", host)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("proxy received no host")
	}
}

func TestWeatherServiceFetchesThroughConnectTunnel(t *testing.T) {
	upstream := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Query().Get("timezone") != "auto" || r.URL.Query().Get("forecast_days") != "3" {
			http.Error(w, "unexpected forecast query", http.StatusBadRequest)
			return
		}
		fmt.Fprint(w, forecastFixture)
	}))
	defer upstream.Close()
	upstreamAddr := strings.TrimPrefix(upstream.URL, "https://")
	connectTarget := make(chan string, 1)
	proxy := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodConnect || r.Host != upstreamAddr {
			http.Error(w, "unexpected proxy request", http.StatusBadRequest)
			return
		}
		select {
		case connectTarget <- r.Host:
		default:
		}
		upstreamConn, err := net.Dial("tcp", upstreamAddr)
		if err != nil {
			http.Error(w, "upstream connect failed", http.StatusBadGateway)
			return
		}
		hijacker, ok := w.(http.Hijacker)
		if !ok {
			upstreamConn.Close()
			http.Error(w, "hijacking unavailable", http.StatusInternalServerError)
			return
		}
		clientConn, _, err := hijacker.Hijack()
		if err != nil {
			upstreamConn.Close()
			return
		}
		defer clientConn.Close()
		defer upstreamConn.Close()
		if _, err := clientConn.Write([]byte("HTTP/1.1 200 Connection Established\r\n\r\n")); err != nil {
			return
		}
		go func() {
			_, _ = io.Copy(upstreamConn, clientConn)
			_ = upstreamConn.Close()
		}()
		_, _ = io.Copy(clientConn, upstreamConn)
	}))
	defer proxy.Close()
	client, err := newWeatherHTTPClient(strings.TrimPrefix(proxy.URL, "http://"))
	if err != nil {
		t.Fatal(err)
	}
	pool := x509.NewCertPool()
	pool.AddCert(upstream.Certificate())
	transport := client.Transport.(*http.Transport)
	transport.TLSClientConfig = &tls.Config{RootCAs: pool}
	svc := newWeatherService(client)
	svc.endpoint = upstream.URL + "/v1/forecast"
	response, fresh := svc.weather(context.Background(), -33.8, 151.2)
	transport.CloseIdleConnections()
	if !fresh || response.Stale || response.Current == nil || len(response.Daily) != 3 {
		t.Fatalf("bad tunneled forecast: %+v", response)
	}
	if got := <-connectTarget; got != upstreamAddr {
		t.Fatalf("proxy CONNECT target = %q, want %q", got, upstreamAddr)
	}
}

func TestWeatherHTTPClientRefusesRedirects(t *testing.T) {
	var requests atomic.Int32
	proxy := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests.Add(1)
		if r.URL.Host != "forecast.test" {
			http.Error(w, "redirect was followed", http.StatusBadGateway)
			return
		}
		http.Redirect(w, r, "https://redirected.example/", http.StatusFound)
	}))
	defer proxy.Close()
	client, err := newWeatherHTTPClient(strings.TrimPrefix(proxy.URL, "http://"))
	if err != nil {
		t.Fatal(err)
	}
	response, err := client.Get("http://forecast.test/v1/forecast")
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusFound {
		t.Fatalf("status = %d, want 302", response.StatusCode)
	}
	if requests.Load() != 1 {
		t.Fatalf("requests = %d, want 1 (redirects must not be followed)", requests.Load())
	}
}

func TestWeatherServiceRequiresExplicitClient(t *testing.T) {
	defer func() {
		if recover() == nil {
			t.Fatal("newWeatherService accepted a nil client")
		}
	}()
	newWeatherService(nil)
}
