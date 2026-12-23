// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"bytes"
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"
)

const (
	defaultProxyAddr         = "127.0.0.1:18080"
	defaultProxyStatusAddr   = "127.0.0.1:18081"
	egressUnavailableMessage = "SCOURGE egress proxy is unavailable. Traffic is disabled rather than using the modem."
	proxyStatusTimeout       = 2 * time.Second
	proxyHandshakeTimeout    = 10 * time.Second
	maxConnectResponseBytes  = 8192
	maxProxyStatusBytes      = 64 << 10
)

var errEgressUnavailable = errors.New("SCOURGE egress proxy is unavailable")

type egressProxy struct {
	proxyAddr        string
	statusAddr       string
	tlsConfig        *tls.Config
	allowTestTargets bool
}

type egressStatus struct {
	Ready             bool   `json:"ready"`
	RouteReady        bool   `json:"route_ready"`
	SelectedInterface string `json:"selected_interface"`
}

// newEgressProxy configures the standard loopback scourge-proxy transport.
// Interface selection, DNS and SO_BINDTODEVICE belong to that service, not to
// individual packages. Both addresses must be numeric loopback IPv4 endpoints.
func newEgressProxy(proxyAddr, statusAddr string) (*egressProxy, error) {
	proxyAddr = strings.TrimSpace(proxyAddr)
	statusAddr = strings.TrimSpace(statusAddr)
	if proxyAddr == "" {
		proxyAddr = defaultProxyAddr
	}
	if statusAddr == "" {
		statusAddr = defaultProxyStatusAddr
	}
	if err := validateLoopbackEndpoint(proxyAddr); err != nil {
		return nil, fmt.Errorf("TRAFFIC_PROXY_ADDR %q: %w", proxyAddr, err)
	}
	if err := validateLoopbackEndpoint(statusAddr); err != nil {
		return nil, fmt.Errorf("TRAFFIC_PROXY_STATUS_ADDR %q: %w", statusAddr, err)
	}
	return &egressProxy{proxyAddr: proxyAddr, statusAddr: statusAddr}, nil
}

func validateLoopbackEndpoint(raw string) error {
	host, portText, err := net.SplitHostPort(raw)
	if err != nil {
		return errors.New("must be an explicit loopback IPv4 address and port")
	}
	ip := net.ParseIP(host)
	if ip == nil || ip.To4() == nil || strings.Contains(host, ":") || !ip.IsLoopback() {
		return errors.New("must use a numeric loopback IPv4 address")
	}
	port, err := strconv.Atoi(portText)
	if err != nil || port < 1 || port > 65535 {
		return errors.New("port must be an integer from 1 to 65535")
	}
	return nil
}

func (p *egressProxy) Addr() string {
	if p == nil {
		return ""
	}
	return p.proxyAddr
}

func (p *egressProxy) StatusAddr() string {
	if p == nil {
		return ""
	}
	return p.statusAddr
}

// status reads the proxy's loopback status endpoint without using ambient
// proxy settings or resolving any non-loopback name.
func (p *egressProxy) status(ctx context.Context) (egressStatus, error) {
	var result egressStatus
	if p == nil {
		return result, fmt.Errorf("%w: no proxy configured", errEgressUnavailable)
	}
	ctx, cancel := context.WithTimeout(ctx, proxyStatusTimeout)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, "http://"+p.statusAddr+"/status", nil)
	if err != nil {
		return result, fmt.Errorf("build proxy status request: %w", err)
	}
	transport := &http.Transport{
		Proxy: nil,
		DialContext: func(ctx context.Context, network, address string) (net.Conn, error) {
			if address != p.statusAddr {
				return nil, fmt.Errorf("%w: unexpected status dial %q", errEgressUnavailable, address)
			}
			dialer := &net.Dialer{Timeout: proxyStatusTimeout}
			conn, err := dialer.DialContext(ctx, network, p.statusAddr)
			if err != nil {
				return nil, fmt.Errorf("%w: status dial: %v", errEgressUnavailable, err)
			}
			return conn, nil
		},
		DisableKeepAlives: true,
	}
	defer transport.CloseIdleConnections()
	client := &http.Client{Transport: transport, Timeout: proxyStatusTimeout}
	resp, err := client.Do(req)
	if err != nil {
		return result, fmt.Errorf("%w: status request: %v", errEgressUnavailable, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return result, fmt.Errorf("%w: status returned HTTP %d", errEgressUnavailable, resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxProxyStatusBytes+1))
	if err != nil {
		return result, fmt.Errorf("%w: read status: %v", errEgressUnavailable, err)
	}
	if len(body) > maxProxyStatusBytes {
		return result, fmt.Errorf("%w: status response exceeds 64 KiB", errEgressUnavailable)
	}
	if err := json.Unmarshal(body, &result); err != nil {
		return result, fmt.Errorf("%w: decode status: %v", errEgressUnavailable, err)
	}
	return result, nil
}

// client routes HTTPS through an explicit CONNECT tunnel to scourge-proxy.
// DialTLSContext returns an already-handshaked connection, so net/http never
// resolves or dials the upstream host directly. Proxy is nil to ignore all
// environment proxy variables; the plain DialContext refuses every direct or
// non-TLS dial as a final fail-closed guard.
func (p *egressProxy) client() *http.Client {
	transport := &http.Transport{
		Proxy: nil,
		DialContext: func(_ context.Context, _, address string) (net.Conn, error) {
			return nil, fmt.Errorf("%w: direct or plain-HTTP dial to %q is refused", errEgressUnavailable, address)
		},
		DialTLSContext:        p.dialTLS,
		ForceAttemptHTTP2:     false,
		DisableKeepAlives:     true,
		ExpectContinueTimeout: time.Second,
	}
	return &http.Client{
		Timeout:       fetchTimeout,
		Transport:     transport,
		CheckRedirect: sameHostHTTPSRedirect,
	}
}

func (p *egressProxy) dialTLS(ctx context.Context, network, address string) (net.Conn, error) {
	if p == nil {
		return nil, fmt.Errorf("%w: no proxy configured", errEgressUnavailable)
	}
	if network != "tcp" && network != "tcp4" && network != "tcp6" {
		return nil, fmt.Errorf("unsupported traffic dial network %q", network)
	}
	host, port, err := net.SplitHostPort(address)
	if err != nil || host == "" || port == "" || strings.ContainsAny(address, "\r\n") {
		return nil, fmt.Errorf("invalid traffic upstream address %q", address)
	}
	if !p.allowTestTargets {
		if port != "443" || (!strings.EqualFold(host, nswSourceHost) && !strings.EqualFold(host, tflSourceHost)) {
			return nil, fmt.Errorf("traffic upstream address %q is not allowlisted", address)
		}
	}

	handshakeCtx, cancel := context.WithTimeout(ctx, proxyHandshakeTimeout)
	defer cancel()
	dialer := &net.Dialer{Timeout: proxyHandshakeTimeout, KeepAlive: 30 * time.Second}
	conn, err := dialer.DialContext(handshakeCtx, "tcp", p.proxyAddr)
	if err != nil {
		return nil, fmt.Errorf("%w: dial %s: %v", errEgressUnavailable, p.proxyAddr, err)
	}
	connected := false
	defer func() {
		if !connected {
			_ = conn.Close()
		}
	}()
	if deadline, ok := handshakeCtx.Deadline(); ok {
		if err := conn.SetDeadline(deadline); err != nil {
			return nil, fmt.Errorf("%w: set proxy deadline: %v", errEgressUnavailable, err)
		}
	}

	// Cancellation during CONNECT or TLS must interrupt a blocked socket read.
	stopWatch := make(chan struct{})
	watchDone := make(chan struct{})
	var stopOnce sync.Once
	go func() {
		select {
		case <-handshakeCtx.Done():
			_ = conn.SetDeadline(time.Now())
		case <-stopWatch:
		}
		close(watchDone)
	}()
	stop := func() {
		stopOnce.Do(func() { close(stopWatch) })
		<-watchDone
	}
	defer stop()

	authority := net.JoinHostPort(host, port)
	if _, err := fmt.Fprintf(conn, "CONNECT %s HTTP/1.1\r\nHost: %s\r\nProxy-Connection: keep-alive\r\n\r\n", authority, authority); err != nil {
		return nil, fmt.Errorf("%w: write CONNECT: %v", errEgressUnavailable, err)
	}
	if err := readConnectResponse(conn); err != nil {
		return nil, err
	}

	config := &tls.Config{MinVersion: tls.VersionTLS12, ServerName: host, NextProtos: []string{"http/1.1"}}
	if p.tlsConfig != nil {
		config = p.tlsConfig.Clone()
		config.ServerName = host
		config.NextProtos = []string{"http/1.1"}
		if config.MinVersion == 0 {
			config.MinVersion = tls.VersionTLS12
		}
	}
	tlsConn := tls.Client(conn, config)
	if err := tlsConn.HandshakeContext(handshakeCtx); err != nil {
		return nil, fmt.Errorf("traffic TLS handshake with %s: %w", host, err)
	}
	stop()
	if err := conn.SetDeadline(time.Time{}); err != nil {
		return nil, fmt.Errorf("clear proxy connection deadline: %w", err)
	}
	connected = true
	return tlsConn, nil
}

func readConnectResponse(conn net.Conn) error {
	response := make([]byte, 0, 256)
	one := []byte{0}
	for len(response) < maxConnectResponseBytes {
		n, err := conn.Read(one)
		if err != nil {
			return fmt.Errorf("%w: read CONNECT response: %v", errEgressUnavailable, err)
		}
		if n == 0 {
			return fmt.Errorf("%w: empty CONNECT response read", errEgressUnavailable)
		}
		response = append(response, one[0])
		if bytes.HasSuffix(response, []byte("\r\n\r\n")) {
			firstLine, _, _ := strings.Cut(string(response), "\r\n")
			fields := strings.Fields(firstLine)
			if len(fields) < 2 || (fields[0] != "HTTP/1.1" && fields[0] != "HTTP/1.0") {
				return fmt.Errorf("%w: malformed CONNECT response %q", errEgressUnavailable, firstLine)
			}
			if fields[1] != "200" {
				return fmt.Errorf("%w: proxy CONNECT returned %q", errEgressUnavailable, firstLine)
			}
			return nil
		}
	}
	return fmt.Errorf("%w: CONNECT response exceeds %d bytes", errEgressUnavailable, maxConnectResponseBytes)
}

func sameHostHTTPSRedirect(req *http.Request, via []*http.Request) error {
	if len(via) >= 5 {
		return errors.New("too many traffic upstream redirects")
	}
	if req.URL.Scheme != "https" {
		return errors.New("traffic upstream redirect must use HTTPS")
	}
	if len(via) == 0 || req.URL.User != nil || req.URL.Host != via[0].URL.Host {
		return errors.New("traffic upstream redirect must stay on the source host without userinfo")
	}
	return nil
}
