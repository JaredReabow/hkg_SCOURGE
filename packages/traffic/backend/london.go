// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"time"
)

type londonDisruption struct {
	ID               string `json:"id"`
	Category         string `json:"category"`
	Location         string `json:"location"`
	CurrentUpdate    string `json:"currentUpdate"`
	LastModifiedTime string `json:"lastModifiedTime"`
	Geography        struct {
		Type        string     `json:"type"`
		Coordinates []*float64 `json:"coordinates"`
	} `json:"geography"`
}

// parseLondonFeed uses the newest disruption modification as the update time.
// TfL provides an array without a feed-wide publication timestamp.
func parseLondonFeed(body []byte) (incidentsResponse, error) {
	var disruptions []londonDisruption
	// The TfL response can start with a UTF-8 byte order mark.
	if err := json.Unmarshal(bytes.TrimPrefix(body, []byte("\xef\xbb\xbf")), &disruptions); err != nil {
		return incidentsResponse{}, fmt.Errorf("decode TfL disruptions: %w", err)
	}
	if disruptions == nil {
		return incidentsResponse{}, errors.New("TfL feed has no disruption array")
	}
	response := incidentsResponse{
		Source:    "Transport for London",
		Incidents: make([]incident, 0, min(len(disruptions), maxIncidents)),
	}
	var latest time.Time
	for _, disruption := range disruptions {
		if modified, err := time.Parse(time.RFC3339, disruption.LastModifiedTime); err == nil && modified.After(latest) {
			latest = modified
		}
		coords := disruption.Geography.Coordinates
		if len(response.Incidents) >= maxIncidents || disruption.Geography.Type != "Point" || len(coords) < 2 || coords[0] == nil || coords[1] == nil {
			continue
		}
		longitude, latitude := *coords[0], *coords[1]
		if latitude < 51.25 || latitude > 51.75 || longitude < -0.6 || longitude > 0.4 {
			continue
		}
		location := cleanText(disruption.Location, 160)
		response.Incidents = append(response.Incidents, incident{
			ID:        cleanText(disruption.ID, 64),
			Category:  cleanText(disruption.Category, 80),
			Title:     location,
			Road:      location,
			Advice:    cleanText(disruption.CurrentUpdate, 240),
			Latitude:  latitude,
			Longitude: longitude,
		})
	}
	if !latest.IsZero() {
		response.LastPublished = latest.UTC().Format(time.RFC3339)
	}
	return response, nil
}
