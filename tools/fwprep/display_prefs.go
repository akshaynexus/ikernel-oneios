// SPDX-License-Identifier: GPL-3.0-or-later

package main

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"

	"github.com/blacktop/go-plist"
)

// The V54AP firmware expects the physical iPhone display pipe to provide
// hardware secure-indicator layers (Medina). The virtual Android surface
// cannot provide those layers. Keep Camera2 access under Android's permission
// and system privacy indicators, and let the guest use its non-Medina path.
func prepareVirtualDisplay(root string) error {
	identity, err := os.ReadFile(filepath.Join(root, "System/Library/Caches/idroid", identityFile))
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		return err
	}
	found := false
	for _, line := range bytes.Split(identity, []byte("\n")) {
		if bytes.Equal(line, []byte("machine=iPhone18,2")) {
			found = true
			break
		}
	}
	if !found {
		return nil
	}
	prefs := filepath.Join(root, "private/var")
	for _, who := range []string{"mobile", "root"} {
		dir := filepath.Join(prefs, who, "Library/Preferences")
		if err := setDisplayPreference(dir, "com.apple.coreanimation", "CAEnableMedina"); err != nil {
			return err
		}
		// This firmware chose a two-plane deep front buffer despite the existing
		// managed preference. BackBoard's domain and ordinary globals reach the
		// compositor before it creates the first IOSurfaces.
		for _, domain := range []string{"com.apple.backboardd", ".GlobalPreferences"} {
			if err := setDisplayPreference(dir, domain, "CAEnableDeepFramebuffer"); err != nil {
				return err
			}
		}
	}
	return setDisplayPreference(filepath.Join(prefs, "preferences"), ".GlobalPreferences", "CAEnableDeepFramebuffer")
}

func setDisplayPreference(dir, domain, key string) error {
	if err := os.MkdirAll(dir, 0755); err != nil {
		return err
	}
	p := filepath.Join(dir, domain+".plist")
	values := map[string]any{}
	raw, err := os.ReadFile(p)
	switch {
	case err == nil:
		if _, err := plist.Unmarshal(raw, &values); err != nil {
			return fmt.Errorf("display preference %s: %w", p, err)
		}
	case !os.IsNotExist(err):
		return err
	}
	if current, ok := values[key].(bool); ok && !current {
		return nil
	}
	values[key] = false
	data, err := plist.Marshal(values, plist.BinaryFormat)
	if err != nil {
		return err
	}
	return writeFileAtomic(p, data)
}
