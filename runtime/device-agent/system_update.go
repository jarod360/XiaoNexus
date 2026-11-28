// SPDX-License-Identifier: Apache-2.0
package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"os/exec"
	"strings"
	"time"
)

const romUpdatePackage = "com.xiaomi.mico.romupdate"

type androidCommand func(context.Context, string, ...string) ([]byte, error)

func runAndroidCommand(ctx context.Context, name string, args ...string) ([]byte, error) {
	// Android 8.1 ships pm/am as shell scripts without a shebang.
	if name == "pm" || name == "am" {
		return exec.CommandContext(ctx, "/system/bin/sh", append([]string{"/system/bin/" + name}, args...)...).CombinedOutput()
	}
	return exec.CommandContext(ctx, "/system/bin/"+name, args...).CombinedOutput()
}

type systemUpdateStatus struct {
	Blocked bool `json:"blocked"`
}

func readSystemUpdate(ctx context.Context, run androidCommand) (systemUpdateStatus, error) {
	installed, err := run(ctx, "pm", "path", romUpdatePackage)
	if err != nil || !strings.HasPrefix(strings.TrimSpace(string(installed)), "package:") {
		return systemUpdateStatus{}, fmt.Errorf("无法读取系统升级组件")
	}
	disabled, err := run(ctx, "pm", "list", "packages", "-d", "--user", "0", romUpdatePackage)
	if err != nil {
		return systemUpdateStatus{}, fmt.Errorf("无法读取系统升级状态")
	}
	for _, line := range strings.Split(string(disabled), "\n") {
		if strings.TrimSpace(line) == "package:"+romUpdatePackage {
			return systemUpdateStatus{Blocked: true}, nil
		}
	}
	return systemUpdateStatus{}, nil
}

func setSystemUpdate(ctx context.Context, blocked bool, run androidCommand) (systemUpdateStatus, error) {
	if _, err := readSystemUpdate(ctx, run); err != nil {
		return systemUpdateStatus{}, err
	}
	action := "enable"
	if blocked {
		action = "disable-user"
	}
	if _, err := run(ctx, "pm", action, "--user", "0", romUpdatePackage); err != nil {
		return systemUpdateStatus{}, fmt.Errorf("设置系统升级失败，请检查 root 权限")
	}
	if blocked {
		if _, err := run(ctx, "am", "force-stop", "--user", "0", romUpdatePackage); err != nil {
			return systemUpdateStatus{}, fmt.Errorf("组件已禁用，停止升级进程失败，请重试")
		}
	}
	state, err := readSystemUpdate(ctx, run)
	if err != nil {
		return state, err
	}
	if state.Blocked != blocked {
		return state, fmt.Errorf("系统升级设置未生效，请检查 root 权限")
	}
	return state, nil
}

func (a *admin) serveSystemUpdate(w http.ResponseWriter, r *http.Request) {
	ctx, cancel := context.WithTimeout(r.Context(), 8*time.Second)
	defer cancel()
	var state systemUpdateStatus
	var err error
	if r.Method == http.MethodPost {
		if a.credential.Initial {
			http.Error(w, "请先设置管理密码", http.StatusForbidden)
			return
		}
		var body struct {
			Blocked *bool `json:"blocked"`
		}
		if !readAdminJSON(w, r, &body) || body.Blocked == nil {
			http.Error(w, "请选择系统升级设置", http.StatusBadRequest)
			return
		}
		state, err = setSystemUpdate(ctx, *body.Blocked, runAndroidCommand)
		if err == nil {
			if state.Blocked {
				a.event("system_update_blocked")
			} else {
				a.event("system_update_allowed")
			}
		}
	} else {
		state, err = readSystemUpdate(ctx, runAndroidCommand)
	}
	if err != nil {
		http.Error(w, err.Error(), http.StatusServiceUnavailable)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(state)
}

