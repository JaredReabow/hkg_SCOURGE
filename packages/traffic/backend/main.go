// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"encoding/json"
	"log"
	"net/http"
	"os"
	"strconv"
	"time"
)

func main() {
	egress, err := newEgressProxy(os.Getenv("TRAFFIC_PROXY_ADDR"), os.Getenv("TRAFFIC_PROXY_STATUS_ADDR"))
	if err != nil {
		log.Fatal(err)
	}
	service, err := newTrafficServiceWithEgress(os.Getenv("TRAFFIC_SOURCE_URL"), egress)
	if err != nil {
		log.Fatal(err)
	}
	port := 48767
	if value := os.Getenv("TRAFFIC_PORT"); value != "" {
		parsed, parseErr := strconv.Atoi(value)
		if parseErr != nil || parsed < 1 || parsed > 65535 {
			log.Fatal("TRAFFIC_PORT must be an integer from 1 to 65535")
		}
		port = parsed
	}
	london, err := newLondonTrafficServiceWithEgress(tflSourceURL, egress)
	if err != nil {
		log.Fatal(err)
	}
	london.parse = parseLondonFeed
	mux := trafficMux(service, london)
	addr := "127.0.0.1:" + strconv.Itoa(port)
	server := &http.Server{
		Addr:              addr,
		Handler:           mux,
		ReadHeaderTimeout: 5 * time.Second,
		ReadTimeout:       10 * time.Second,
		WriteTimeout:      60 * time.Second,
		IdleTimeout:       120 * time.Second,
	}
	log.Printf("SCOURGE live traffic %s listening on %s (egress proxy %s)", version, addr, egress.Addr())
	log.Fatal(server.ListenAndServe())
}

func trafficMux(nsw, london *trafficService) *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /health", func(w http.ResponseWriter, r *http.Request) {
		writeJSON(w, http.StatusOK, nsw.health(r.Context()))
	})
	mux.HandleFunc("GET /location", func(w http.ResponseWriter, r *http.Request) {
		writeJSON(w, http.StatusOK, readVehicleLocation(r.Context(), runBusctl, time.Now()))
	})
	mux.HandleFunc("GET /incidents", func(w http.ResponseWriter, r *http.Request) {
		var service *trafficService
		switch r.URL.Query().Get("location") {
		case "", "nsw":
			service = nsw
		case "london":
			service = london
		default:
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "location must be nsw or london"})
			return
		}
		response, fresh, fetchErr := service.incidents(r.Context())
		if fetchErr != nil || !fresh {
			if fetchErr != nil {
				log.Printf("traffic refresh failed: %v", fetchErr)
			}
			writeJSON(w, http.StatusServiceUnavailable, response)
			return
		}
		writeJSON(w, http.StatusOK, response)
	})
	mux.HandleFunc("/", func(w http.ResponseWriter, _ *http.Request) {
		http.NotFound(w, nil)
	})
	return mux
}

func writeJSON(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	if err := json.NewEncoder(w).Encode(value); err != nil {
		log.Printf("encode traffic response: %v", err)
	}
}
