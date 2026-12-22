// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

//go:build !linux

package main

import (
	"fmt"
	"net"
	"syscall"
)

// bindToInterface fails closed on platforms without the Linux device-binding
// implementation. This keeps host development builds from silently falling
// back to the default route.
func bindToInterface(dialer *net.Dialer, iface string) {
	dialer.Control = func(_, _ string, _ syscall.RawConn) error {
		return fmt.Errorf("%w: interface binding to %s requires Linux", errEgressUnavailable, iface)
	}
}
