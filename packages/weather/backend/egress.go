// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/http"
	"os"
	"strings"
	"time"
)

const (
	weatherEgressEnv      = "WEATHER_EGRESS_INTERFACES"
	defaultWeatherEgress  = "wlan0"
	maxInterfaceNameBytes = 15
)

var cellularInterfacePrefixes = []string{"rmnet", "wwan", "ncm"}

// defaultWeatherEgressInterfaces returns the only interface used without an
// explicit operator override. Recovery and USB interfaces are opt-in.
func defaultWeatherEgressInterfaces() []string {
	return []string{defaultWeatherEgress}
}

// weatherEgressInterfaces reads and validates the interface allowlist. Missing
// configuration defaults to wlan0; explicitly empty or invalid configuration
// fails closed.
func weatherEgressInterfaces() ([]string, error) {
	raw, ok := os.LookupEnv(weatherEgressEnv)
	if !ok {
		raw = defaultWeatherEgress
	}
	return parseWeatherEgressInterfaces(raw)
}

// parseWeatherEgressInterfaces normalizes a comma-separated allowlist and
// rejects empty entries, malformed device names, and cellular/modem devices.
func parseWeatherEgressInterfaces(raw string) ([]string, error) {
	var interfaces []string
	seen := make(map[string]bool)
	for _, part := range strings.Split(raw, ",") {
		name := strings.TrimSpace(part)
		if name == "" {
			return nil, fmt.Errorf("%s contains an empty interface name", weatherEgressEnv)
		}
		if len(name) > maxInterfaceNameBytes || strings.ContainsAny(name, " \t\r\n,/") {
			return nil, fmt.Errorf("invalid interface name %q in %s", name, weatherEgressEnv)
		}
		if isCellularInterface(name) {
			return nil, fmt.Errorf("refusing cellular/modem egress interface %q; configure an explicit non-modem interface", name)
		}
		if !seen[name] {
			seen[name] = true
			interfaces = append(interfaces, name)
		}
	}
	if len(interfaces) == 0 {
		return nil, errors.New("no allowed weather egress interfaces configured")
	}
	return interfaces, nil
}

// isCellularInterface matches the modem interfaces used for BlueLink traffic
// and related cellular devices.
func isCellularInterface(name string) bool {
	lower := strings.ToLower(name)
	for _, prefix := range cellularInterfacePrefixes {
		if strings.HasPrefix(lower, prefix) {
			return true
		}
	}
	return false
}

// dialWithInterfaces tries only the configured interfaces. There is no
// default-route fallback if every bind fails.
func dialWithInterfaces(dialers []*net.Dialer, ctx context.Context, network, address string) (net.Conn, error) {
	if len(dialers) == 0 {
		return nil, errors.New("no allowed weather egress interfaces")
	}
	var lastErr error
	for _, dialer := range dialers {
		conn, err := dialer.DialContext(ctx, network, address)
		if err == nil {
			return conn, nil
		}
		lastErr = err
	}
	if lastErr == nil {
		lastErr = errors.New("all allowed weather egress interfaces failed")
	}
	return nil, lastErr
}

// newWeatherHTTPClient creates an HTTP client whose HTTP and DNS sockets are
// bound to the allowed interfaces. Proxies are disabled so traffic cannot be
// redirected through the default route.
func newWeatherHTTPClient(interfaces []string) *http.Client {
	resolverDialers := make([]*net.Dialer, 0, len(interfaces))
	for _, name := range interfaces {
		resolverDialers = append(resolverDialers, &net.Dialer{
			Timeout: 5 * time.Second,
			Control: bindToInterface(name),
		})
	}
	resolver := &net.Resolver{
		PreferGo: true,
		Dial: func(ctx context.Context, network, address string) (net.Conn, error) {
			return dialWithInterfaces(resolverDialers, ctx, network, address)
		},
	}
	dialers := make([]*net.Dialer, 0, len(interfaces))
	for _, name := range interfaces {
		dialers = append(dialers, &net.Dialer{
			Timeout:  5 * time.Second,
			Control:  bindToInterface(name),
			Resolver: resolver,
		})
	}
	transport := &http.Transport{
		Proxy: nil,
		DialContext: func(ctx context.Context, network, address string) (net.Conn, error) {
			return dialWithInterfaces(dialers, ctx, network, address)
		},
		ForceAttemptHTTP2:     true,
		MaxIdleConns:          4,
		IdleConnTimeout:       30 * time.Second,
		TLSHandshakeTimeout:   5 * time.Second,
		ResponseHeaderTimeout: 10 * time.Second,
		ExpectContinueTimeout: time.Second,
	}
	return &http.Client{Timeout: fetchTimeout, Transport: transport}
}
