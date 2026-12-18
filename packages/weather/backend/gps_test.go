// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func gpsFrame(position string) string {
	var frame strings.Builder
	fmt.Fprintf(&frame, "ay %d", len(position))
	for _, value := range []byte(position) {
		fmt.Fprintf(&frame, " %d", value)
	}
	return frame.String()
}

func TestGPSPositionDecodeLongitudeFirstAndReducePrecision(t *testing.T) {
	lat, lon, err := parseGPSPosition(gpsFrame("151.2093,-33.8688"))
	if err != nil || lat != -33.87 || lon != 151.21 {
		t.Fatalf("unexpected forecast coordinates: %v, %v, %v", lat, lon, err)
	}
	for _, invalid := range []string{
		"ay 11 49 50", "ay 4 256 1 50 50", "s \"1,2\"",
		gpsFrame("181,10"), gpsFrame("20,-91"), gpsFrame("0,0"),
		gpsFrame("20,NaN"), gpsFrame("20,10,30"), gpsFrame("20,"),
	} {
		if _, _, err := parseGPSPosition(invalid); err == nil {
			t.Errorf("accepted invalid position %q", invalid)
		}
	}
}

func TestGPSDiagnosticRequiresRecent3DFix(t *testing.T) {
	now := time.Date(2026, 12, 17, 21, 25, 53, 0, time.UTC)
	diag := `s "Ver=,Date=2026/12/17,Time=21:25:46,Mnt_Gyro=0,of_Satellite=4,GPS_Stat=3D Fix"`
	if !gpsFixFresh(diag, now) {
		t.Fatal("rejected recent 3D fix")
	}
	for _, bad := range []string{
		strings.ReplaceAll(diag, "3D Fix", "No Fix"),
		strings.ReplaceAll(diag, "21:25:46", "21:25:20"),
		strings.ReplaceAll(diag, "21:25:46", "21:26:20"),
		strings.ReplaceAll(diag, "2026/12/17", "invalid"),
	} {
		if gpsFixFresh(bad, now) {
			t.Errorf("accepted invalid diagnostic %s", bad)
		}
	}
}

func TestGPSWeatherEndpointUsesLocationAndReportsUnavailable(t *testing.T) {
	svc, _ := testService(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if q := r.URL.Query(); q.Get("latitude") != "-33.8700" || q.Get("longitude") != "151.2100" {
			t.Error("forecast request did not use GPS coordinates")
		}
		fmt.Fprint(w, forecastFixture)
	}))
	svc.gps = func(context.Context) (float64, float64, error) { return -33.87, 151.21, nil }
	request := httptest.NewRequest(http.MethodGet, "/weather?location=gps", nil)
	handler := weatherHandler(svc)
	res := httptest.NewRecorder()
	handler.ServeHTTP(res, request)
	if res.Code != http.StatusOK || !strings.Contains(res.Body.String(), "temperatureC") || strings.Contains(res.Body.String(), "151.21") {
		t.Fatalf("unexpected GPS forecast response: %d %s", res.Code, res.Body.String())
	}
	svc.gps = func(context.Context) (float64, float64, error) { return 0, 0, errGPSUnavailable }
	res = httptest.NewRecorder()
	handler.ServeHTTP(res, request)
	if res.Code != http.StatusServiceUnavailable || !strings.Contains(res.Body.String(), "gps_unavailable") {
		t.Fatalf("unexpected missing-fix response: %d %s", res.Code, res.Body.String())
	}
}
