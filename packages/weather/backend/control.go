// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"
	"sync"
	"time"
)

const (
	controlMaxBody = 1024
	controlMinTTL  = 2 * time.Second
	controlMaxTTL  = 5 * time.Second
)

var allowedActions = map[string]bool{
	"open_app_grid": true, "show_traffic_page": true,
	"open_weather": true, "open_connect": true, "open_wifi": true,
	"open_tweaks": true, "open_battery": true, "open_reboot": true,
	"back": true,
}

type controlCommand struct {
	ID        uint64    `json:"id"`
	Action    string    `json:"action"`
	ExpiresAt time.Time `json:"expiresAt"`
}

type controlPlane struct {
	mu      sync.Mutex
	now     func() time.Time
	session string
	nextID  uint64
	pending *controlCommand
	claimed bool
}

func newControlPlane() *controlPlane { return &controlPlane{now: time.Now} }

func (c *controlPlane) newSession() (string, error) {
	var raw [16]byte
	if _, err := rand.Read(raw[:]); err != nil {
		return "", err
	}
	token := hex.EncodeToString(raw[:])
	c.mu.Lock()
	c.session, c.pending, c.claimed = token, nil, false
	c.mu.Unlock()
	return token, nil
}

func (c *controlPlane) activeSession() string {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.session
}

func (c *controlPlane) sessionIsActive(session string) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return session != "" && session == c.session
}

func (c *controlPlane) enqueue(session, action string, ttl time.Duration) (controlCommand, error) {
	if !allowedActions[action] {
		return controlCommand{}, errors.New("action is not allowed")
	}
	if ttl < controlMinTTL || ttl > controlMaxTTL {
		return controlCommand{}, errors.New("ttlMs must be from 2000 to 5000")
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if session == "" || session != c.session {
		return controlCommand{}, errors.New("session is no longer active")
	}
	if c.pending != nil && c.now().Before(c.pending.ExpiresAt) {
		return controlCommand{}, errors.New("a command is already pending")
	}
	c.pending, c.claimed = nil, false
	c.nextID++
	command := controlCommand{ID: c.nextID, Action: action, ExpiresAt: c.now().Add(ttl)}
	c.pending = &command
	return command, nil
}

func (c *controlPlane) claim(session string) (controlCommand, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.pending == nil || session == "" || session != c.session {
		return controlCommand{}, false
	}
	if !c.now().Before(c.pending.ExpiresAt) {
		c.pending, c.claimed = nil, false
		return controlCommand{}, false
	}
	if c.claimed {
		return controlCommand{}, false
	}
	c.claimed = true
	return *c.pending, true
}

func (c *controlPlane) acknowledge(session string, id uint64) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.pending == nil || !c.claimed || session == "" || session != c.session || id != c.pending.ID {
		return false
	}
	c.pending, c.claimed = nil, false
	return true
}

type sessionRequest struct {
	Session string `json:"session"`
}
type actionRequest struct {
	Session string `json:"session"`
	Action  string `json:"action"`
	TTLMS   int    `json:"ttlMs"`
}
type ackRequest struct {
	Session string `json:"session"`
	ID      uint64 `json:"id"`
}

func controlHandler(c *controlPlane) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /control/session", func(w http.ResponseWriter, _ *http.Request) {
		session := c.activeSession()
		if session == "" {
			writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "Home control bridge is not active"})
			return
		}
		writeJSON(w, http.StatusOK, sessionRequest{Session: session})
	})
	mux.HandleFunc("POST /control/session", func(w http.ResponseWriter, r *http.Request) {
		if !decodeControlJSON(w, r, &struct{}{}) {
			return
		}
		session, err := c.newSession()
		if err != nil {
			writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "could not establish session"})
			return
		}
		writeJSON(w, http.StatusOK, sessionRequest{Session: session})
	})
	mux.HandleFunc("POST /control/action", func(w http.ResponseWriter, r *http.Request) {
		var request actionRequest
		if !decodeControlJSON(w, r, &request) {
			return
		}
		command, err := c.enqueue(request.Session, request.Action, time.Duration(request.TTLMS)*time.Millisecond)
		if err != nil {
			status := http.StatusBadRequest
			if strings.Contains(err.Error(), "pending") {
				status = http.StatusConflict
			}
			if strings.Contains(err.Error(), "session") {
				status = http.StatusConflict
			}
			writeJSON(w, status, map[string]string{"error": err.Error()})
			return
		}
		writeJSON(w, http.StatusAccepted, command)
	})
	mux.HandleFunc("GET /control/next", func(w http.ResponseWriter, r *http.Request) {
		if len(r.URL.Query()) != 1 || len(r.URL.Query()["session"]) != 1 {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "session is required"})
			return
		}
		session := r.URL.Query().Get("session")
		if !c.sessionIsActive(session) {
			writeJSON(w, http.StatusConflict, map[string]string{"error": "Home control session expired"})
			return
		}
		command, ok := c.claim(session)
		if !ok {
			w.WriteHeader(http.StatusNoContent)
			return
		}
		writeJSON(w, http.StatusOK, command)
	})
	mux.HandleFunc("POST /control/ack", func(w http.ResponseWriter, r *http.Request) {
		var request ackRequest
		if !decodeControlJSON(w, r, &request) {
			return
		}
		if !c.acknowledge(request.Session, request.ID) {
			writeJSON(w, http.StatusConflict, map[string]string{"error": "command expired, already acknowledged, or session changed"})
			return
		}
		writeJSON(w, http.StatusOK, map[string]bool{"acknowledged": true})
	})
	mux.HandleFunc("/control/", func(w http.ResponseWriter, _ *http.Request) { http.NotFound(w, nil) })
	return mux
}

func decodeControlJSON(w http.ResponseWriter, r *http.Request, value any) bool {
	r.Body = http.MaxBytesReader(w, r.Body, controlMaxBody)
	defer r.Body.Close()
	decoder := json.NewDecoder(r.Body)
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(value); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid JSON request"})
		return false
	}
	if err := decoder.Decode(new(any)); err != io.EOF {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "request must contain one JSON object"})
		return false
	}
	return true
}
