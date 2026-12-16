// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only

package main

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestControlWhitelistOneShotAndAcknowledgement(t *testing.T) {
	c := newControlPlane()
	var session string
	var err error
	for _, action := range []string{
		"open_app_grid", "show_traffic_page", "open_weather", "open_connect",
		"open_wifi", "open_tweaks", "open_battery", "open_reboot", "back",
	} {
		// Each action is accepted and consumed once in its own fresh session.
		session, err = c.newSession()
		if err != nil {
			t.Fatal(err)
		}
		command, err := c.enqueue(session, action, 3*time.Second)
		if err != nil {
			t.Fatalf("rejected %q: %v", action, err)
		}
		if _, err := c.enqueue(session, action, 3*time.Second); err == nil {
			t.Fatalf("accepted second pending command %q", action)
		}
		got, ok := c.claim(session)
		if !ok || got.ID != command.ID || got.Action != action {
			t.Fatalf("claim mismatch: %+v %v", got, ok)
		}
		if _, ok = c.claim(session); ok {
			t.Fatal("claimed same command twice")
		}
		if !c.acknowledge(session, command.ID) {
			t.Fatal("valid ack rejected")
		}
		if c.acknowledge(session, command.ID) {
			t.Fatal("duplicate ack accepted")
		}
	}
	if _, err := c.enqueue(session, "raw_touch", 3*time.Second); err == nil {
		t.Fatal("accepted arbitrary action")
	}
}

func TestControlDropsStaleCommandAcrossSessionAndExpiry(t *testing.T) {
	c := newControlPlane()
	now := time.Now()
	c.now = func() time.Time { return now }
	old, _ := c.newSession()
	command, err := c.enqueue(old, "open_weather", 2*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	newSession, err := c.newSession()
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := c.claim(old); ok {
		t.Fatal("old session received command")
	}
	if _, ok := c.claim(newSession); ok {
		t.Fatal("reload replayed old command")
	}
	command, err = c.enqueue(newSession, "back", 2*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	now = now.Add(2 * time.Second)
	if _, ok := c.claim(newSession); ok {
		t.Fatal("expired command was delivered")
	}
	if c.acknowledge(newSession, command.ID) {
		t.Fatal("expired command ack accepted")
	}
}

func TestControlRejectsInvalidTTLAndStaleSession(t *testing.T) {
	c := newControlPlane()
	session, _ := c.newSession()
	for _, ttl := range []time.Duration{0, time.Second, 6 * time.Second} {
		if _, err := c.enqueue(session, "back", ttl); err == nil {
			t.Fatalf("accepted ttl %s", ttl)
		}
	}
	c.newSession()
	if _, err := c.enqueue(session, "back", 3*time.Second); err == nil {
		t.Fatal("accepted stale session")
	}
}

func TestControlHTTPRoutesAndStrictJSON(t *testing.T) {
	c := newControlPlane()
	h := controlHandler(c)
	request := httptest.NewRequest(http.MethodPost, "/control/session", strings.NewReader("{}"))
	response := httptest.NewRecorder()
	h.ServeHTTP(response, request)
	if response.Code != http.StatusOK {
		t.Fatalf("session: %d %s", response.Code, response.Body)
	}
	var started sessionRequest
	if err := json.Unmarshal(response.Body.Bytes(), &started); err != nil || started.Session == "" {
		t.Fatalf("bad session: %+v %v", started, err)
	}
	body, _ := json.Marshal(actionRequest{Session: started.Session, Action: "open_app_grid", TTLMS: 4000})
	response = httptest.NewRecorder()
	h.ServeHTTP(response, httptest.NewRequest(http.MethodPost, "/control/action", bytes.NewReader(body)))
	if response.Code != http.StatusAccepted {
		t.Fatalf("queue: %d %s", response.Code, response.Body)
	}
	response = httptest.NewRecorder()
	h.ServeHTTP(response, httptest.NewRequest(http.MethodGet, "/control/next?session="+started.Session, nil))
	if response.Code != http.StatusOK {
		t.Fatalf("claim: %d", response.Code)
	}
	var command controlCommand
	if err := json.Unmarshal(response.Body.Bytes(), &command); err != nil {
		t.Fatal(err)
	}
	ackBody, _ := json.Marshal(ackRequest{Session: started.Session, ID: command.ID})
	response = httptest.NewRecorder()
	h.ServeHTTP(response, httptest.NewRequest(http.MethodPost, "/control/ack", bytes.NewReader(ackBody)))
	if response.Code != http.StatusOK {
		t.Fatalf("ack: %d %s", response.Code, response.Body)
	}
	badBody := `{"session":"` + started.Session + `","action":"raw_keycode","ttlMs":3000}`
	response = httptest.NewRecorder()
	h.ServeHTTP(response, httptest.NewRequest(http.MethodPost, "/control/action", strings.NewReader(badBody)))
	if response.Code != http.StatusBadRequest {
		t.Fatalf("invalid action: %d", response.Code)
	}
	response = httptest.NewRecorder()
	h.ServeHTTP(response, httptest.NewRequest(http.MethodPost, "/control/session", strings.NewReader(`{} {}`)))
	if response.Code != http.StatusBadRequest {
		t.Fatalf("accepted trailing JSON: %d", response.Code)
	}
}
