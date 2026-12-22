// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//go:build !linux

package main

import (
	"fmt"
	"syscall"
)

// bindToInterface fails closed on non-Linux hosts where device-bound
// sockets are unavailable. Forecast fetches therefore cannot use a default
// route during host builds.
func bindToInterface(name string) func(string, string, syscall.RawConn) error {
	return func(_, _ string, _ syscall.RawConn) error {
		return fmt.Errorf("weather egress interface binding to %q requires Linux", name)
	}
}
