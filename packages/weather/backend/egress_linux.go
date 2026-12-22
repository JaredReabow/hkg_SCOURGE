// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//go:build linux

package main

import (
	"fmt"
	"syscall"
)

// bindToInterface limits a socket to one Linux network device with
// SO_BINDTODEVICE.
func bindToInterface(name string) func(string, string, syscall.RawConn) error {
	return func(_, _ string, conn syscall.RawConn) error {
		var sockErr error
		if err := conn.Control(func(fd uintptr) {
			sockErr = syscall.SetsockoptString(int(fd), syscall.SOL_SOCKET, syscall.SO_BINDTODEVICE, name)
		}); err != nil {
			return err
		}
		if sockErr != nil {
			return fmt.Errorf("bind weather egress to %q: %w", name, sockErr)
		}
		return nil
	}
}
