// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0

package health

import (
	"bytes"
	"encoding/json"
	"os"
	"reflect"
	"testing"
)

// Los mismos casos los recorre crates/mobile/src/health.rs: si los dos cálculos divergen, falla uno de los dos.
func TestSharedFixtureCases(t *testing.T) {
	raw, err := os.ReadFile("../../../../tests/fixtures/health/cases.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		Name           string          `json:"name"`
		Status         json.RawMessage `json:"status"`
		Now            int64           `json:"now"`
		LeaseLostSince *int64          `json:"lease_lost_since"`
		Want           struct {
			Level   string   `json:"level"`
			Text    string   `json:"text"`
			Reasons []string `json:"reasons"`
		} `json:"want"`
	}
	if err := json.Unmarshal(raw, &cases); err != nil {
		t.Fatal(err)
	}
	if len(cases) == 0 {
		t.Fatal("sin casos")
	}
	for _, c := range cases {
		// Igual que app.go: los números llegan como json.Number.
		dec := json.NewDecoder(bytes.NewReader(c.Status))
		dec.UseNumber()
		var status map[string]any
		if err := dec.Decode(&status); err != nil {
			t.Fatalf("%s: %v", c.Name, err)
		}
		a := AssessAt(status, c.Now, c.LeaseLostSince)
		if a.Level() != c.Want.Level || a.Text != c.Want.Text || !reflect.DeepEqual(a.Reasons, c.Want.Reasons) {
			t.Errorf("%s: %s %q %v; quería %s %q %v", c.Name, a.Level(), a.Text, a.Reasons, c.Want.Level, c.Want.Text, c.Want.Reasons)
		}
	}
}
