// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"bytes"
	"context"
	"fmt"
	"math"
	"os/exec"
	"strconv"
	"strings"
	"time"
)

type vehicleLocation struct {
	Available bool   `json:"available"`
	Supported bool   `json:"supported"`
	Region    string `json:"region,omitempty"`
	Message   string `json:"message,omitempty"`
}

const (
	locationBusName     = "com.lge.hkmc.avn.locationmanager"
	locationObject      = "/com/lge/hkmc/avn/locationmanager"
	locationTimeout     = 2 * time.Second
	locationMaxAge      = 30 * time.Second
	locationOutputLimit = 2048
)

// readVehicleLocation checks a current GPS fix before selecting a supported
// area. Vehicle coordinates stay inside the proxy and are never logged.
func readVehicleLocation(ctx context.Context, run func(context.Context, string, ...string) ([]byte, error), now time.Time) vehicleLocation {
	unavailable := vehicleLocation{Message: "No current vehicle GPS fix. Choose NSW or London manually."}
	callCtx, cancel := context.WithTimeout(ctx, locationTimeout)
	defer cancel()
	call := func(method string) ([]byte, error) {
		return run(callCtx, "/usr/bin/busctl", "call", "--system", locationBusName, locationObject, locationBusName, method)
	}
	diag, err := call("GetGPSDiag")
	if err != nil || !freshGPSFix(string(diag), now) {
		return unavailable
	}
	data, err := call("GetCurrentPosition")
	if err != nil || len(data) > 256 {
		return unavailable
	}
	coords, err := parseBusctlByteArray(string(data))
	if err != nil {
		return unavailable
	}
	parts := strings.Split(coords, ",")
	if len(parts) != 2 {
		return unavailable
	}
	lon, errLon := strconv.ParseFloat(strings.TrimSpace(parts[0]), 64)
	lat, errLat := strconv.ParseFloat(strings.TrimSpace(parts[1]), 64)
	if errLon != nil || errLat != nil || math.IsNaN(lon) || math.IsNaN(lat) || lon < -180 || lon > 180 || lat < -90 || lat > 90 {
		return unavailable
	}
	region := vehicleTrafficRegion(lat, lon)
	if region == "" {
		return vehicleLocation{Available: true, Message: "GPS location is outside automatic feed coverage. Choose NSW or London manually."}
	}
	return vehicleLocation{Available: true, Supported: true, Region: region}
}

// freshGPSFix checks the timestamp and fix fields in the vendor's diagnostic
// string. A small allowance covers wall clock skew between calls.
func freshGPSFix(output string, now time.Time) bool {
	if len(output) > locationOutputLimit {
		return false
	}
	value := strings.TrimSpace(output)
	if len(value) < 4 || !strings.HasPrefix(value, `s "`) || !strings.HasSuffix(value, `"`) {
		return false
	}
	fields := make(map[string]string)
	for _, field := range strings.Split(value[3:len(value)-1], ",") {
		key, text, ok := strings.Cut(field, "=")
		switch strings.TrimSpace(key) {
		case "Date", "Time", "GPS_Stat":
			key = strings.TrimSpace(key)
			if !ok || fields[key] != "" {
				return false
			}
			fields[key] = strings.TrimSpace(text)
			if fields[key] == "" {
				return false
			}
		}
	}
	if fields["GPS_Stat"] != "2D Fix" && fields["GPS_Stat"] != "3D Fix" {
		return false
	}
	stamp, err := time.Parse("2006/01/02 15:04:05", fields["Date"]+" "+fields["Time"])
	age := now.Sub(stamp)
	return err == nil && age >= -5*time.Second && age <= locationMaxAge
}

// Use conservative interior windows to avoid assigning neighboring regions
// to the wrong feed. Manual selection covers areas near the boundaries.
func vehicleTrafficRegion(lat, lon float64) string {
	switch {
	case lat >= -35 && lat <= -29.5 && lon >= 144 && lon <= 151,
		lat >= -34.7 && lat <= -32.2 && lon >= 151 && lon <= 151.8:
		return "nsw"
	case lat >= 51.35 && lat <= 51.63 && lon >= -0.26 && lon <= 0.09:
		return "london"
	default:
		return ""
	}
}

func parseBusctlByteArray(output string) (string, error) {
	fields := strings.Fields(strings.TrimSpace(output))
	if len(fields) < 2 || fields[0] != "ay" {
		return "", fmt.Errorf("unexpected position reply signature")
	}
	count, err := strconv.Atoi(fields[1])
	if err != nil || count < 3 || count > 64 || len(fields) != count+2 {
		return "", fmt.Errorf("invalid position reply length")
	}
	buf := make([]byte, count)
	for i, field := range fields[2:] {
		v, err := strconv.ParseUint(field, 10, 8)
		if err != nil || v == 0 {
			return "", fmt.Errorf("invalid position reply byte")
		}
		buf[i] = byte(v)
	}
	return string(buf), nil
}

// Limit stdout while the child is running, not after it exits.
type locationOutput struct{ buffer bytes.Buffer }

func (b *locationOutput) Write(p []byte) (int, error) {
	if len(p) > locationOutputLimit-b.buffer.Len() {
		return 0, fmt.Errorf("location response exceeded byte limit")
	}
	return b.buffer.Write(p)
}

func runBusctl(ctx context.Context, executable string, args ...string) ([]byte, error) {
	cmd := exec.CommandContext(ctx, executable, args...)
	var stdout locationOutput
	cmd.Stdout = &stdout
	if err := cmd.Run(); err != nil {
		return nil, err
	}
	return stdout.buffer.Bytes(), nil
}
