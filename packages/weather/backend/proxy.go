// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"fmt"
	"net"
	"net/http"
	"net/netip"
	"net/url"
	"time"
)

const proxyAddress = "127.0.0.1:18080"

// weatherProxyURL accepts only an explicit IPv4 loopback address for the
// shared scourge-proxy HTTP CONNECT listener.
func weatherProxyURL(raw string) (*url.URL, error) {
	addr, err := netip.ParseAddrPort(raw)
	if err != nil || !addr.Addr().Is4() || !addr.Addr().IsLoopback() || addr.Port() == 0 {
		return nil, fmt.Errorf("weather proxy must be an explicit IPv4 loopback host:port, got %q", raw)
	}
	return &url.URL{Scheme: "http", Host: addr.String()}, nil
}

// newWeatherHTTPClient routes all forecast traffic through the shared
// scourge-proxy loopback listener. It ignores ambient proxy settings, refuses
// redirects, and never falls back to a direct connection when the proxy is
// unavailable. Proxy-side DNS and interface selection are enforced by
// scourge-proxy.
func newWeatherHTTPClient(proxyAddr string) (*http.Client, error) {
	proxyURL, err := weatherProxyURL(proxyAddr)
	if err != nil {
		return nil, err
	}
	proxyHost := proxyURL.Host
	dialer := &net.Dialer{Timeout: 4 * time.Second, KeepAlive: 30 * time.Second}
	transport := &http.Transport{
		Proxy: http.ProxyURL(proxyURL),
		DialContext: func(ctx context.Context, network, address string) (net.Conn, error) {
			if address != proxyHost {
				return nil, fmt.Errorf("refusing direct weather dial to %q; use proxy %s", address, proxyHost)
			}
			return dialer.DialContext(ctx, network, address)
		},
		ForceAttemptHTTP2:     true,
		MaxIdleConns:          4,
		IdleConnTimeout:       30 * time.Second,
		TLSHandshakeTimeout:   5 * time.Second,
		ResponseHeaderTimeout: 10 * time.Second,
		ExpectContinueTimeout: time.Second,
	}
	return &http.Client{
		Timeout:   fetchTimeout,
		Transport: transport,
		CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}, nil
}
