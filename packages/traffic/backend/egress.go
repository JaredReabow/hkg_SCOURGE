// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/http"
	"strings"
	"time"
)

const (
	defaultEgressInterface   = "usb0"
	egressUnavailableMessage = "Approved non-cellular network is unavailable. Traffic is disabled rather than using the modem."
)

var errEgressUnavailable = errors.New("approved non-cellular network is unavailable")

type egressPolicy struct {
	iface string
}

// newEgressPolicy validates an explicitly approved, non-cellular egress
// interface. Approved interfaces are usb0 (the Pi USB gadget link, default),
// wlan0/wlan1, and Bluetooth PAN interfaces named bnep<number>.
func newEgressPolicy(iface string) (*egressPolicy, error) {
	iface = strings.TrimSpace(iface)
	if iface == "" {
		iface = defaultEgressInterface
	}
	if len(iface) > 15 || strings.ContainsAny(iface, "/ \t\r\n") {
		return nil, fmt.Errorf("TRAFFIC_EGRESS_IFACE %q is not a valid interface name", iface)
	}
	if !approvedEgressInterface(iface) {
		return nil, fmt.Errorf("TRAFFIC_EGRESS_IFACE %q is not an approved non-cellular interface (allowed: usb0, wlan0, wlan1, bnep<number>)", iface)
	}
	return &egressPolicy{iface: iface}, nil
}

func approvedEgressInterface(iface string) bool {
	switch iface {
	case "usb0", "wlan0", "wlan1":
		return true
	}
	if !strings.HasPrefix(iface, "bnep") || len(iface) == len("bnep") {
		return false
	}
	for _, char := range iface[len("bnep"):] {
		if char < '0' || char > '9' {
			return false
		}
	}
	return true
}

func (p *egressPolicy) Interface() string {
	if p == nil {
		return ""
	}
	return p.iface
}

// ready verifies that the approved interface exists, is up, and has a usable
// non-loopback address. Socket binding still enforces the choice per dial.
func (p *egressPolicy) ready() error {
	if p == nil || p.iface == "" {
		return fmt.Errorf("%w: no approved egress interface configured", errEgressUnavailable)
	}
	iface, err := net.InterfaceByName(p.iface)
	if err != nil {
		return fmt.Errorf("%w: interface %s not found", errEgressUnavailable, p.iface)
	}
	if iface.Flags&net.FlagUp == 0 {
		return fmt.Errorf("%w: interface %s is down", errEgressUnavailable, p.iface)
	}
	addrs, err := iface.Addrs()
	if err != nil {
		return fmt.Errorf("%w: cannot inspect interface %s", errEgressUnavailable, p.iface)
	}
	for _, addr := range addrs {
		ip, _, parseErr := net.ParseCIDR(addr.String())
		if parseErr != nil || ip == nil || ip.IsLoopback() || ip.IsLinkLocalUnicast() {
			continue
		}
		if ip.To4() != nil || ip.To16() != nil {
			return nil
		}
	}
	return fmt.Errorf("%w: interface %s has no usable address", errEgressUnavailable, p.iface)
}

func (p *egressPolicy) dialer() *net.Dialer {
	dialer := &net.Dialer{
		Timeout:   10 * time.Second,
		KeepAlive: 30 * time.Second,
	}
	bindToInterface(dialer, p.iface)
	return dialer
}

func (p *egressPolicy) client() *http.Client {
	dialer := p.dialer()
	resolver := &net.Resolver{
		PreferGo: true,
		Dial: func(ctx context.Context, network, address string) (net.Conn, error) {
			if err := p.ready(); err != nil {
				return nil, err
			}
			return dialer.DialContext(ctx, network, address)
		},
	}
	dialer.Resolver = resolver
	transport := &http.Transport{
		Proxy: nil, // never let environment proxies reroute approved traffic
		DialContext: func(ctx context.Context, network, address string) (net.Conn, error) {
			if err := p.ready(); err != nil {
				return nil, err
			}
			return dialer.DialContext(ctx, network, address)
		},
		ForceAttemptHTTP2:     true,
		MaxIdleConns:          4,
		IdleConnTimeout:       30 * time.Second,
		TLSHandshakeTimeout:   10 * time.Second,
		ExpectContinueTimeout: time.Second,
	}
	return &http.Client{
		Timeout:       fetchTimeout,
		Transport:     transport,
		CheckRedirect: sameHostHTTPSRedirect,
	}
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
