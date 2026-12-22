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
	egress, err := weatherEgressInterfaces()
	if err != nil {
		log.Fatal(err)
	}
	listener, err := net.Listen("tcp4", listenAddress)
	if err != nil {
		log.Fatal(err)
	}
	log.Printf("SCOURGE live weather %s listening on %s", version, listenAddress)
	server := &http.Server{
		Handler:           weatherHandler(newWeatherService(newWeatherHTTPClient(egress))),
		ReadHeaderTimeout: 2 * time.Second,
		ReadTimeout:       5 * time.Second,
		WriteTimeout:      fetchTimeout + 3*time.Second,
		IdleTimeout:       15 * time.Second,
		MaxHeaderBytes:    8 << 10,
	}
	log.Fatal(server.Serve(listener))
}
