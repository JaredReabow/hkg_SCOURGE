// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

// Package main provides a compact, read-only proxy for public Open-Meteo
// forecast data with a read-only vehicle location option.
package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net/http"
	"net/url"
	"strconv"
	"sync"
	"time"
)

const (
	version         = "0.2.3"
	forecastURL     = "https://api.open-meteo.com/v1/forecast"
	maxBodyBytes    = 64 << 10
	maxCacheEntries = 32
	cacheTTL        = 10 * time.Minute
	fetchTimeout    = 12 * time.Second
)

type currentWeather struct {
	TemperatureC    float64 `json:"temperatureC"`
	HumidityPct     int     `json:"humidityPct"`
	WeatherCode     int     `json:"weatherCode"`
	WindKmh         float64 `json:"windKmh"`
	ObservationTime string  `json:"observationTime"`
}

type dailyWeather struct {
	Date          string  `json:"date"`
	MinC          float64 `json:"minC"`
	MaxC          float64 `json:"maxC"`
	RainChancePct int     `json:"rainChancePct"`
}

type weatherResponse struct {
	Source    string          `json:"source"`
	Stale     bool            `json:"stale"`
	FetchedAt string          `json:"fetchedAt,omitempty"`
	Current   *currentWeather `json:"current,omitempty"`
	Daily     []dailyWeather  `json:"daily,omitempty"`
	Error     string          `json:"error,omitempty"`
}

type healthResponse struct {
	Version string `json:"version"`
}

type openMeteoResponse struct {
	UTCOffsetSeconds *int `json:"utc_offset_seconds"`
	Current          struct {
		Time               string   `json:"time"`
		Temperature2m      *float64 `json:"temperature_2m"`
		RelativeHumidity2m *int     `json:"relative_humidity_2m"`
		WeatherCode        *int     `json:"weather_code"`
		WindSpeed10m       *float64 `json:"wind_speed_10m"`
	} `json:"current"`
	Daily struct {
		Time                     []string  `json:"time"`
		Temperature2mMax         []float64 `json:"temperature_2m_max"`
		Temperature2mMin         []float64 `json:"temperature_2m_min"`
		PrecipitationProbability []int     `json:"precipitation_probability_max"`
	} `json:"daily"`
}

type cacheEntry struct {
	response weatherResponse
	fetched  time.Time
}

type weatherService struct {
	gps      gpsReader
	gpsSlot  chan struct{}
	client   *http.Client
	now      func() time.Time
	endpoint string

	mu        sync.RWMutex
	refreshMu sync.Mutex // One upstream request at a time; recheck cache after acquiring.
	cache     map[string]cacheEntry
}

func newWeatherService(client *http.Client) *weatherService {
	if client == nil {
		panic("weather service requires an explicit HTTP client")
	}
	return &weatherService{client: client, now: time.Now, endpoint: forecastURL, cache: make(map[string]cacheEntry), gps: vehicleForecastPosition, gpsSlot: make(chan struct{}, 1)}
}

func (s *weatherService) weather(ctx context.Context, lat, lon float64) (weatherResponse, bool) {
	key := coordinateKey(lat, lon)
	if entry, ok := s.fresh(key, s.now()); ok {
		return entry.response, true
	}
	s.refreshMu.Lock()
	defer s.refreshMu.Unlock()
	if entry, ok := s.fresh(key, s.now()); ok {
		return entry.response, true
	}
	response, err := s.fetch(ctx, lat, lon)
	if err != nil {
		if entry, ok := s.get(key); ok {
			stale := entry.response
			stale.Stale = true
			stale.Error = "weather refresh unavailable; showing expired data"
			return stale, false
		}
		return weatherResponse{Source: sourceLabel, Stale: true, Daily: []dailyWeather{}, Error: "weather currently unavailable"}, false
	}
	entry := cacheEntry{response: response, fetched: s.now()}
	s.mu.Lock()
	if len(s.cache) >= maxCacheEntries {
		oldestKey := ""
		var oldest time.Time
		for candidate, cached := range s.cache {
			if oldestKey == "" || cached.fetched.Before(oldest) {
				oldestKey, oldest = candidate, cached.fetched
			}
		}
		delete(s.cache, oldestKey)
	}
	s.cache[key] = entry
	s.mu.Unlock()
	return response, true
}

func (s *weatherService) fetch(parent context.Context, lat, lon float64) (weatherResponse, error) {
	ctx, cancel := context.WithTimeout(parent, fetchTimeout)
	defer cancel()
	u, _ := url.Parse(s.endpoint)
	q := u.Query()
	q.Set("latitude", strconv.FormatFloat(lat, 'f', 4, 64))
	q.Set("longitude", strconv.FormatFloat(lon, 'f', 4, 64))
	q.Set("current", "temperature_2m,relative_humidity_2m,weather_code,wind_speed_10m")
	q.Set("daily", "temperature_2m_max,temperature_2m_min,precipitation_probability_max")
	q.Set("forecast_days", "3")
	q.Set("timezone", "auto")
	u.RawQuery = q.Encode()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, u.String(), nil)
	if err != nil {
		return weatherResponse{}, err
	}
	req.Header.Set("Accept", "application/json")
	resp, err := s.client.Do(req)
	if err != nil {
		return weatherResponse{}, fmt.Errorf("fetch forecast: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return weatherResponse{}, fmt.Errorf("forecast returned HTTP %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxBodyBytes+1))
	if err != nil {
		return weatherResponse{}, fmt.Errorf("read forecast: %w", err)
	}
	if len(body) > maxBodyBytes {
		return weatherResponse{}, errors.New("forecast exceeds 64 KiB limit")
	}
	var raw openMeteoResponse
	if err := json.Unmarshal(body, &raw); err != nil {
		return weatherResponse{}, fmt.Errorf("decode forecast: %w", err)
	}
	// A successful HTTP response is not a usable forecast unless the requested
	// current reading and all three daily rows are present. Reject partial
	// upstream payloads instead of presenting zero values as live weather.
	if raw.Current.Time == "" || raw.Current.Temperature2m == nil ||
		raw.Current.RelativeHumidity2m == nil || raw.Current.WeatherCode == nil ||
		raw.Current.WindSpeed10m == nil || len(raw.Daily.Time) != 3 ||
		len(raw.Daily.Temperature2mMin) != 3 || len(raw.Daily.Temperature2mMax) != 3 ||
		len(raw.Daily.PrecipitationProbability) != 3 {
		return weatherResponse{}, errors.New("forecast missing requested conditions")
	}
	return mapForecast(raw, s.now()), nil
}

const sourceLabel = "Open-Meteo forecast (open-meteo.com); independent public model data"

func mapForecast(raw openMeteoResponse, fetched time.Time) weatherResponse {
	observation := observationTime(raw.Current.Time, raw.UTCOffsetSeconds)
	daily := make([]dailyWeather, 0, 3)
	for i := 0; i < len(raw.Daily.Time) && i < 3; i++ {
		if i >= len(raw.Daily.Temperature2mMin) || i >= len(raw.Daily.Temperature2mMax) || i >= len(raw.Daily.PrecipitationProbability) {
			break
		}
		daily = append(daily, dailyWeather{Date: raw.Daily.Time[i], MinC: raw.Daily.Temperature2mMin[i], MaxC: raw.Daily.Temperature2mMax[i], RainChancePct: raw.Daily.PrecipitationProbability[i]})
	}
	return weatherResponse{Source: sourceLabel, FetchedAt: fetched.UTC().Format(time.RFC3339), Stale: false,
		Current: &currentWeather{TemperatureC: *raw.Current.Temperature2m, HumidityPct: *raw.Current.RelativeHumidity2m, WeatherCode: *raw.Current.WeatherCode, WindKmh: *raw.Current.WindSpeed10m, ObservationTime: observation}, Daily: daily}
}

// observationTime converts Open-Meteo's timezone-local timestamp using the
// response's UTC offset. Without a valid offset, the local wall time is
// ambiguous and must not be presented as an absolute time.
func observationTime(local string, offsetSeconds *int) string {
	if offsetSeconds == nil || *offsetSeconds%60 != 0 || *offsetSeconds < -24*60*60 || *offsetSeconds > 24*60*60 {
		return ""
	}
	zone := time.FixedZone("", *offsetSeconds)
	parsed, err := time.ParseInLocation("2006-01-02T15:04", local, zone)
	if err != nil {
		return ""
	}
	return parsed.Format(time.RFC3339)
}

func (s *weatherService) fresh(key string, now time.Time) (cacheEntry, bool) {
	entry, ok := s.get(key)
	if !ok || now.Sub(entry.fetched) >= cacheTTL {
		return cacheEntry{}, false
	}
	return entry, true
}

func (s *weatherService) get(key string) (cacheEntry, bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	e, ok := s.cache[key]
	return e, ok
}

func coordinateKey(lat, lon float64) string { return fmt.Sprintf("%.4f,%.4f", lat, lon) }

func parseCoordinates(r *http.Request) (float64, float64, error) {
	return parseCoordinateValues(r.URL.Query())
}

func parseCoordinateValues(query url.Values) (float64, float64, error) {
	if len(query) != 2 || len(query["lat"]) != 1 || len(query["lon"]) != 1 {
		return 0, 0, errors.New("lat and lon are required")
	}
	latText, lonText := query.Get("lat"), query.Get("lon")
	if latText == "" || lonText == "" {
		return 0, 0, errors.New("lat and lon are required")
	}
	lat, err := strconv.ParseFloat(latText, 64)
	if err != nil || math.IsNaN(lat) || math.IsInf(lat, 0) || lat < -90 || lat > 90 {
		return 0, 0, errors.New("lat must be a decimal from -90 to 90")
	}
	lon, err := strconv.ParseFloat(lonText, 64)
	if err != nil || math.IsNaN(lon) || math.IsInf(lon, 0) || lon < -180 || lon > 180 {
		return 0, 0, errors.New("lon must be a decimal from -180 to 180")
	}
	return lat, lon, nil
}

func weatherHandler(s *weatherService) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /health", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, http.StatusOK, healthResponse{Version: version})
	})
	mux.HandleFunc("GET /weather", func(w http.ResponseWriter, r *http.Request) {
		query := r.URL.Query()
		var lat, lon float64
		var err error
		if len(query) == 1 && len(query["location"]) == 1 && query.Get("location") == "gps" {
			select {
			case s.gpsSlot <- struct{}{}:
				lat, lon, err = s.gps(r.Context())
				<-s.gpsSlot
			default:
				err = errGPSUnavailable
			}
			if err != nil {
				writeJSON(w, http.StatusServiceUnavailable, map[string]string{"code": "gps_unavailable"})
				return
			}
		} else {
			lat, lon, err = parseCoordinates(r)
			if err != nil {
				writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
				return
			}
		}
		response, fresh := s.weather(r.Context(), lat, lon)
		status := http.StatusOK
		if !fresh && response.Current == nil {
			status = http.StatusServiceUnavailable
		}
		writeJSON(w, status, response)
	})
	mux.HandleFunc("/", func(w http.ResponseWriter, _ *http.Request) { http.NotFound(w, nil) })
	return mux
}

func writeJSON(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(value)
}
