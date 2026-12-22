// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

//go:build linux

package main

import (
	"fmt"
	"net"
	"syscall"
)

// bindToInterface pins every socket dialed by this dialer to the approved
// interface using SO_BINDTODEVICE. Linux requires CAP_NET_RAW (or root) for
// this option; failure is fail-closed.
func bindToInterface(dialer *net.Dialer, iface string) {
	dialer.Control = func(_, _ string, conn syscall.RawConn) error {
		var socketErr error
		if err := conn.Control(func(fd uintptr) {
			socketErr = syscall.SetsockoptString(int(fd), syscall.SOL_SOCKET, syscall.SO_BINDTODEVICE, iface)
		}); err != nil {
			return fmt.Errorf("%w: bind to %s: %v", errEgressUnavailable, iface, err)
		}
		if socketErr != nil {
			return fmt.Errorf("%w: bind to %s: %v", errEgressUnavailable, iface, socketErr)
		}
		return nil
	}
}
