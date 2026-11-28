// SPDX-License-Identifier: Apache-2.0
package main

import (
	"context"
	"errors"
	"reflect"
	"strings"
	"testing"
)

func TestSystemUpdateToggle(t *testing.T) {
	blocked := false
	var mutations []string
	run := func(_ context.Context, name string, args ...string) ([]byte, error) {
		command := name + " " + strings.Join(args, " ")
		switch command {
		case "pm path " + romUpdatePackage:
			return []byte("package:/system/priv-app/MicoRomUpdate/MicoRomUpdate.apk\n"), nil
		case "pm list packages -d --user 0 " + romUpdatePackage:
			if blocked {
				return []byte("package:" + romUpdatePackage + "\n"), nil
			}
			return nil, nil
		case "pm disable-user --user 0 " + romUpdatePackage:
			blocked = true
		case "am force-stop --user 0 " + romUpdatePackage:
		case "pm enable --user 0 " + romUpdatePackage:
			blocked = false
		default:
			t.Fatalf("unexpected Android command %q", command)
		}
		mutations = append(mutations, command)
		return nil, nil
	}
	for _, want := range []bool{true, true, false} {
		state, err := setSystemUpdate(context.Background(), want, run)
		if err != nil || state.Blocked != want {
			t.Fatalf("state=%+v error=%v", state, err)
		}
	}
	want := []string{"pm disable-user --user 0 " + romUpdatePackage, "am force-stop --user 0 " + romUpdatePackage, "pm disable-user --user 0 " + romUpdatePackage, "am force-stop --user 0 " + romUpdatePackage, "pm enable --user 0 " + romUpdatePackage}
	if !reflect.DeepEqual(mutations, want) {
		t.Fatalf("mutations=%v", mutations)
	}
}

func TestSystemUpdateReadFailureDoesNotMutate(t *testing.T) {
	calls := 0
	run := func(_ context.Context, name string, args ...string) ([]byte, error) {
		calls++
		return nil, errors.New("unavailable")
	}
	if _, err := setSystemUpdate(context.Background(), true, run); err == nil || calls != 1 {
		t.Fatalf("error=%v calls=%d", err, calls)
	}
}

func TestSystemUpdateRejectsUnchangedState(t *testing.T) {
	run := func(_ context.Context, name string, args ...string) ([]byte, error) {
		if args[0] == "path" {
			return []byte("package:/system/MicoRomUpdate.apk"), nil
		}
		return nil, nil
	}
	if _, err := setSystemUpdate(context.Background(), true, run); err == nil {
		t.Fatal("accepted a package manager command that did not disable the updater")
	}
}
