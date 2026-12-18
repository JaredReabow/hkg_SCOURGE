// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"errors"
	"math"
	"net/url"
	"os/exec"
	"strconv"
	"strings"
	"time"
)

const locationManager = "com.lge.hkmc.avn.locationmanager"
const maxFixAge = 30 * time.Second

var errGPSUnavailable = errors.New("vehicle GPS unavailable")

type gpsReader func(context.Context) (float64, float64, error)

func callLocationManager(ctx context.Context, method string) (string, error) {
	output, err := exec.CommandContext(ctx, "/usr/bin/busctl", "call", "--system",
		locationManager, "/com/lge/hkmc/avn/locationmanager", locationManager, method).Output()
	return string(output), err
}

// vehicleForecastPosition checks fix age before reading the current position.
// Round the coordinates to roughly kilometre precision before sending them to
// the forecast provider. GPS coordinates stay out of the HTTP response.
func vehicleForecastPosition(ctx context.Context) (float64, float64, error) {
	ctx, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	diag, err := callLocationManager(ctx, "GetGPSDiag")
	if err != nil || !gpsFixFresh(diag, time.Now()) {
		return 0, 0, errGPSUnavailable
	}
	position, err := callLocationManager(ctx, "GetCurrentPosition")
	if err != nil {
		return 0, 0, errGPSUnavailable
	}
	return parseGPSPosition(position)
}

func gpsFixFresh(output string, now time.Time) bool {
	value, ok := strings.CutPrefix(strings.TrimSpace(output), "s ")
	if !ok || len(value) > 2048 {
		return false
	}
	diag, err := strconv.Unquote(value)
	if err != nil {
		return false
	}
	fields := make(map[string]string)
	for _, field := range strings.Split(diag, ",") {
		key, value, ok := strings.Cut(strings.TrimSpace(field), "=")
		if !ok {
			continue
		}
		if _, seen := fields[key]; seen {
			return false
		}
		fields[key] = strings.TrimSpace(value)
	}
	if fields["GPS_Stat"] != "3D Fix" {
		return false
	}
	fix, err := time.Parse("2006/01/02 15:04:05", fields["Date"]+" "+fields["Time"])
	age := now.Sub(fix)
	return err == nil && age >= -5*time.Second && age <= maxFixAge
}

func parseGPSPosition(output string) (float64, float64, error) {
	if len(output) > 256 {
		return 0, 0, errGPSUnavailable
	}
	fields := strings.Fields(output)
	if len(fields) < 3 || fields[0] != "ay" {
		return 0, 0, errGPSUnavailable
	}
	count, err := strconv.Atoi(fields[1])
	if err != nil || count != len(fields)-2 || count > 48 {
		return 0, 0, errGPSUnavailable
	}
	position := make([]byte, count)
	for i, field := range fields[2:] {
		value, err := strconv.ParseUint(field, 10, 8)
		if err != nil || !strings.ContainsRune("0123456789-+.,", rune(value)) {
			return 0, 0, errGPSUnavailable
		}
		position[i] = byte(value)
	}
	lonText, latText, ok := strings.Cut(string(position), ",")
	if !ok {
		return 0, 0, errGPSUnavailable
	}
	lat, lon, err := parseCoordinateValues(url.Values{"lat": {latText}, "lon": {lonText}})
	if err != nil || (lat == 0 && lon == 0) {
		return 0, 0, errGPSUnavailable
	}
	return math.Round(lat*100) / 100, math.Round(lon*100) / 100, nil
}
