// SPDX-License-Identifier: Apache-2.0
package main

import (
	"strings"
	"testing"
	"time"
)

func TestPushDNDBoundaries(t *testing.T) {
	for _, test := range []struct {
		start, end, now string
		want            bool
	}{
		{"22:00", "08:00", "21:59", false}, {"22:00", "08:00", "22:00", true},
		{"22:00", "08:00", "00:00", true}, {"22:00", "08:00", "07:59", true},
		{"22:00", "08:00", "08:00", false}, {"09:00", "17:00", "12:00", true},
		{"09:00", "17:00", "17:00", false},
	} {
		now, _ := time.ParseInLocation("15:04", test.now, time.FixedZone("Shanghai", 8*3600))
		d := pushDND{true, test.start, test.end}
		if d.active(now) != test.want {
			t.Fatalf("%+v", test)
		}
		d.Enabled = false
		if d.active(now) {
			t.Fatal("disabled schedule was active")
		}
	}
}

func TestPushDNDScript(t *testing.T) {
	d := pushDND{true, "22:00", "08:00"}
	data, err := d.script()
	if err != nil {
		t.Fatal(err)
	}
	script := string(data)
	for _, part := range []string{"--timestart 14:00:00 --timestop 23:59:59", "--dport 7979", "! -s 127.0.0.1/32"} {
		if !strings.Contains(script, part) {
			t.Fatalf("missing %q", part)
		}
	}
	// 08:00 Shanghai is 00:00 UTC, so the entire UTC midnight boundary is exclusive.
	if strings.Count(script, "-A NEXUS_PUSH_DND") != 1 {
		t.Fatal("unexpected midnight interval")
	}
	wrap, _ := (pushDND{true, "07:00", "09:00"}).script()
	if !strings.Contains(string(wrap), "--timestart 23:00:00 --timestop 23:59:59") || !strings.Contains(string(wrap), "--timestart 00:00:00 --timestop 00:59:59") {
		t.Fatal("UTC wrap interval incorrect")
	}
	for _, d := range []pushDND{{true, "22:00", "22:00"}, {true, "bad", "08:00"}, {true, "9:00", "17:00"}} {
		if _, err := d.script(); err == nil {
			t.Fatal("accepted invalid schedule")
		}
	}
	d = pushDND{false, "22:00", "08:00"}
	data, _ = d.script()
	if strings.Contains(string(data), "-A NEXUS_PUSH_DND") {
		t.Fatal("disabled schedule contains a block rule")
	}
}
