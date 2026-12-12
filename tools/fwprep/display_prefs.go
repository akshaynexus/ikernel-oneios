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
	for _, who := range []string{"mobile", "root"} {
		dir := filepath.Join(root, "private/var", who, "Library/Preferences")
		if err := os.MkdirAll(dir, 0755); err != nil {
			return err
		}
		p := filepath.Join(dir, "com.apple.coreanimation.plist")
		values := map[string]any{}
		raw, err := os.ReadFile(p)
		switch {
		case err == nil:
			if _, err := plist.Unmarshal(raw, &values); err != nil {
				return fmt.Errorf("Core Animation preference for %s: %w", who, err)
			}
		case !os.IsNotExist(err):
			return err
		}
		if current, ok := values["CAEnableMedina"].(bool); ok && !current {
			continue
		}
		values["CAEnableMedina"] = false
		data, err := plist.Marshal(values, plist.BinaryFormat)
		if err != nil {
			return err
		}
		if err := writeFileAtomic(p, data); err != nil {
			return err
		}
	}
	return nil
}
