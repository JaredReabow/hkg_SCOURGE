// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"log"
	"net"
	"net/http"
	"time"
)

const listenAddress = "127.0.0.1:48768"

func main() {
	listener, err := net.Listen("tcp4", listenAddress)
	if err != nil {
		log.Fatal(err)
	}
	log.Printf("SCOURGE live weather/control %s listening on %s", version, listenAddress)
	mux := http.NewServeMux()
	mux.Handle("/", weatherHandler(newWeatherService(nil)))
	mux.Handle("/control/", controlHandler(newControlPlane()))
	server := &http.Server{
		Handler:           mux,
		ReadHeaderTimeout: 2 * time.Second,
		ReadTimeout:       5 * time.Second,
		WriteTimeout:      fetchTimeout + 3*time.Second,
		IdleTimeout:       15 * time.Second,
		MaxHeaderBytes:    8 << 10,
	}
	log.Fatal(server.Serve(listener))
}
