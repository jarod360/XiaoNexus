// SPDX-License-Identifier: Apache-2.0
package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"
)

type pushDND struct {
	Enabled bool   `json:"enabled"`
	Start   string `json:"start"`
	End     string `json:"end"`
}

func minuteOfDay(value string) (int, error) {
	t, err := time.Parse("15:04", value)
	if err != nil || len(value) != 5 {
		return 0, errors.New("请用 HH:MM 设置时间")
	}
	return t.Hour()*60 + t.Minute(), nil
}

func (d pushDND) validate() error {
	start, err := minuteOfDay(d.Start)
	if err != nil {
		return err
	}
	end, err := minuteOfDay(d.End)
	if err != nil {
		return err
	}
	if start == end {
		return errors.New("起止时间需要不同")
	}
	return nil
}

func (d pushDND) active(now time.Time) bool {
	if !d.Enabled {
		return false
	}
	local := now.In(time.FixedZone("Asia/Shanghai", 8*60*60))
	minute := local.Hour()*60 + local.Minute()
	start, _ := minuteOfDay(d.Start)
	end, _ := minuteOfDay(d.End)
	if start < end {
		return minute >= start && minute < end
	}
	return minute >= start || minute < end
}

func (d pushDND) script() ([]byte, error) {
	if err := d.validate(); err != nil {
		return nil, err
	}
	metadata, err := json.Marshal(d)
	if err != nil {
		return nil, err
	}
	rules := ""
	if d.Enabled {
		start, _ := minuteOfDay(d.Start)
		end, _ := minuteOfDay(d.End)
		// xt_time uses UTC. Store Shanghai's inclusive start and exclusive end.
		start = ((start - 8*60 + 24*60) % (24 * 60)) * 60
		end = (((end-8*60+24*60)%(24*60))*60 + 86400 - 1) % 86400
		stamp := func(second int) string { return fmt.Sprintf("%02d:%02d:%02d", second/3600, second/60%60, second%60) }
		rule := func(first, last int) string {
			return fmt.Sprintf("-A NEXUS_PUSH_DND -p tcp -m time --timestart %s --timestop %s -j REJECT --reject-with tcp-reset\n", stamp(first), stamp(last))
		}
		if start <= end {
			rules = rule(start, end)
		} else {
			rules = rule(start, 86399) + rule(0, end)
		}
	}
	script := "#!/system/bin/sh\n# XIAONEXUS_PUSH_DND " + string(metadata) + "\nset -eu\n" +
		"/system/bin/iptables-restore --noflush <<'XIAONEXUS_RULES'\n*filter\n:NEXUS_PUSH_DND - [0:0]\n-F NEXUS_PUSH_DND\n" + rules +
		"COMMIT\nXIAONEXUS_RULES\n" +
		"/system/bin/iptables -C INPUT -p tcp ! -s 127.0.0.1/32 --dport 7979 -j NEXUS_PUSH_DND 2>/dev/null || /system/bin/iptables -I INPUT 1 -p tcp ! -s 127.0.0.1/32 --dport 7979 -j NEXUS_PUSH_DND\n"
	return []byte(script), nil
}

func (a *admin) pushDNDPath() string {
	return filepath.Join(filepath.Dir(a.dir), "service.d", "zz-xiaonexus-push-dnd.sh")
}

func (a *admin) readPushDND() (pushDND, error) {
	data, err := os.ReadFile(a.pushDNDPath())
	if errors.Is(err, os.ErrNotExist) {
		return pushDND{Start: "22:00", End: "08:00"}, nil
	}
	if err != nil {
		return pushDND{}, err
	}
	lines := strings.SplitN(string(data), "\n", 3)
	const prefix = "# XIAONEXUS_PUSH_DND "
	if len(lines) < 2 || !strings.HasPrefix(lines[1], prefix) {
		return pushDND{}, errors.New("勿扰配置无法读取")
	}
	var d pushDND
	if err := json.Unmarshal([]byte(strings.TrimPrefix(lines[1], prefix)), &d); err != nil {
		return d, err
	}
	return d, d.validate()
}

func (a *admin) savePushDND(ctx context.Context, d pushDND) error {
	data, err := d.script()
	if err != nil {
		return err
	}
	path := a.pushDNDPath()
	previous, err := os.ReadFile(path)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		return err
	}
	file, err := os.CreateTemp(filepath.Dir(path), ".push-dnd-*")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	if err := file.Chmod(0700); err != nil {
		file.Close()
		return err
	}
	_, writeErr := file.Write(data)
	syncErr := file.Sync()
	closeErr := file.Close()
	if err := errors.Join(writeErr, syncErr, closeErr); err != nil {
		return err
	}
	rollbackRules := func() error {
		if len(previous) == 0 {
			previous, _ = (pushDND{Start: "22:00", End: "08:00"}).script()
		}
		if err := os.WriteFile(file.Name(), previous, 0700); err != nil {
			return err
		}
		rollback, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		_, err := runAndroidCommand(rollback, "sh", file.Name())
		return err
	}
	if _, err := runAndroidCommand(ctx, "sh", file.Name()); err != nil {
		return errors.Join(fmt.Errorf("勿扰规则未应用，请检查 root 和防火墙支持"), rollbackRules())
	}
	if err := os.Rename(file.Name(), path); err != nil {
		return errors.Join(err, rollbackRules())
	}
	return nil
}

func (a *admin) servePushDND(w http.ResponseWriter, r *http.Request) {
	if r.Method == http.MethodPost {
		if a.credential.Initial {
			http.Error(w, "请先设置管理密码", http.StatusForbidden)
			return
		}
		var d pushDND
		if !readAdminJSON(w, r, &d) {
			http.Error(w, "勿扰设置格式错误", http.StatusBadRequest)
			return
		}
		if err := d.validate(); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		ctx, cancel := context.WithTimeout(r.Context(), 8*time.Second)
		defer cancel()
		if err := a.savePushDND(ctx, d); err != nil {
			http.Error(w, err.Error(), http.StatusServiceUnavailable)
			return
		}
		a.event("push_dnd_saved")
	}
	d, err := a.readPushDND()
	if err != nil {
		http.Error(w, "勿扰配置无法读取", http.StatusServiceUnavailable)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(struct {
		pushDND
		Active   bool   `json:"active"`
		Timezone string `json:"timezone"`
	}{d, d.active(time.Now()), "Asia/Shanghai"})
}
