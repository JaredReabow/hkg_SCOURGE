// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"net/http"
	"net/http/httptest"
	"os"
	"reflect"
	"sync/atomic"
	"testing"
)

func TestParseWeatherEgressInterfaces(t *testing.T) {
	got, err := parseWeatherEgressInterfaces("wlan0, usb0, wlan0")
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{"wlan0", "usb0"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("interfaces = %v, want %v", got, want)
	}
	got, err = parseWeatherEgressInterfaces("wlan0,ownerusb0")
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{"wlan0", "ownerusb0"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("explicit override interfaces = %v, want %v", got, want)
	}
	for _, raw := range []string{
		"", " ", "wlan0,", ",wlan0", "rmnet_usb0", "wlan0,rmnet_usb0",
		"wwan0", "NCM0", "ncmF0", "toolonginterfacename", "wlan0/usb0", "wlan0 usb0",
	} {
		if _, err := parseWeatherEgressInterfaces(raw); err == nil {
			t.Errorf("accepted invalid egress interface list %q", raw)
		}
	}
}

func TestWeatherEgressInterfacesDefaultsToWLAN0(t *testing.T) {
	old, wasSet := os.LookupEnv(weatherEgressEnv)
	if err := os.Unsetenv(weatherEgressEnv); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if wasSet {
			_ = os.Setenv(weatherEgressEnv, old)
		} else {
			_ = os.Unsetenv(weatherEgressEnv)
		}
	})
	got, err := weatherEgressInterfaces()
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{"wlan0"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("default interfaces = %v, want %v", got, want)
	}
}

func TestWeatherEgressInterfacesEnv(t *testing.T) {
	t.Setenv(weatherEgressEnv, "wlan0,lo")
	got, err := weatherEgressInterfaces()
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{"wlan0", "lo"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("interfaces = %v, want %v", got, want)
	}
	t.Setenv(weatherEgressEnv, "rmnet_usb0")
	if _, err := weatherEgressInterfaces(); err == nil {
		t.Fatal("accepted cellular egress interface from environment")
	}
	t.Setenv(weatherEgressEnv, "")
	if _, err := weatherEgressInterfaces(); err == nil {
		t.Fatal("accepted empty egress interface environment")
	}
}

func TestWeatherHTTPClientUsesGuardedTransport(t *testing.T) {
	client := newWeatherHTTPClient(defaultWeatherEgressInterfaces())
	if client.Timeout != fetchTimeout {
		t.Fatalf("timeout = %s, want %s", client.Timeout, fetchTimeout)
	}
	transport, ok := client.Transport.(*http.Transport)
	if !ok {
		t.Fatalf("transport type = %T, want *http.Transport", client.Transport)
	}
	if transport.Proxy != nil {
		t.Fatal("proxy must be disabled to prevent fallback egress")
	}
	if transport.DialContext == nil {
		t.Fatal("guarded DialContext is missing")
	}
}

func TestNewWeatherServiceNilUsesGuardedClient(t *testing.T) {
	svc := newWeatherService(nil)
	transport, ok := svc.client.Transport.(*http.Transport)
	if !ok {
		t.Fatalf("transport type = %T, want *http.Transport", svc.client.Transport)
	}
	if transport.Proxy != nil || transport.DialContext == nil {
		t.Fatal("default weather service client must use guarded egress")
	}
}

func TestWeatherHTTPClientDoesNotFallBackToDefaultRoute(t *testing.T) {
	var called atomic.Bool
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		called.Store(true)
		w.WriteHeader(http.StatusOK)
	}))
	defer server.Close()
	client := newWeatherHTTPClient([]string{"no-such-if"})
	if _, err := client.Get(server.URL); err == nil {
		t.Fatal("request succeeded without an allowed egress interface")
	}
	if called.Load() {
		t.Fatal("request reached a server through disallowed egress")
	}
}

func TestWeatherHTTPClientRejectsEmptyInterfaceList(t *testing.T) {
	client := newWeatherHTTPClient(nil)
	transport, ok := client.Transport.(*http.Transport)
	if !ok {
		t.Fatalf("transport type = %T, want *http.Transport", client.Transport)
	}
	if conn, err := transport.DialContext(context.Background(), "tcp", "127.0.0.1:1"); err == nil {
		conn.Close()
		t.Fatal("dial succeeded with no allowed egress interfaces")
	}
}
