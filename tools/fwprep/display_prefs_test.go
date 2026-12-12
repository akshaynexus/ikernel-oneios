// SPDX-License-Identifier: GPL-3.0-or-later

package main

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/blacktop/go-plist"
)

func TestPrepareVirtualDisplay(t *testing.T) {
	for _, model := range []string{"", "iPhone14,7", "iPhone18,2", "iPhone18,20"} {
		t.Run(model, func(t *testing.T) {
			root := t.TempDir()
			dir := filepath.Join(root, "System/Library/Caches/idroid")
			if err := os.MkdirAll(dir, 0755); err != nil {
				t.Fatal(err)
			}
			if model != "" {
				if err := os.WriteFile(filepath.Join(dir, identityFile), []byte("machine="+model+"\nboard=V54AP\n"), 0644); err != nil {
					t.Fatal(err)
				}
			}
			mobile := filepath.Join(root, "private/var/mobile/Library/Preferences")
			if err := os.MkdirAll(mobile, 0755); err != nil {
				t.Fatal(err)
			}
			if err := writePlist(filepath.Join(mobile, "com.apple.coreanimation.plist"), map[string]any{"Unrelated": true}); err != nil {
				t.Fatal(err)
			}
			for i := 0; i < 2; i++ {
				if err := prepareVirtualDisplay(root); err != nil {
					t.Fatal(err)
				}
			}
			for _, rel := range []string{
				"mobile/Library/Preferences/com.apple.backboardd.plist",
				"mobile/Library/Preferences/.GlobalPreferences.plist",
				"root/Library/Preferences/com.apple.backboardd.plist",
				"root/Library/Preferences/.GlobalPreferences.plist",
				"preferences/.GlobalPreferences.plist",
			} {
				raw, err := os.ReadFile(filepath.Join(root, "private/var", rel))
				if model != "iPhone18,2" {
					if !os.IsNotExist(err) {
						t.Fatalf("other model affected at %s: %v", rel, err)
					}
					continue
				}
				if err != nil {
					t.Fatal(err)
				}
				var m map[string]any
				if _, err := plist.Unmarshal(raw, &m); err != nil || m["CAEnableDeepFramebuffer"] != false || m["CAEnableFramebufferCompression"] != false || m["CAEnableIOSurfaceCompression"] != false {
					t.Fatalf("wrong scanout preference in %s: %#v %v", rel, m, err)
				}
			}
			for _, who := range []string{"mobile", "root"} {
				file := filepath.Join(root, "private/var", who, "Library/Preferences/com.apple.coreanimation.plist")
				raw, err := os.ReadFile(file)
				if who == "root" && model != "iPhone18,2" {
					if !os.IsNotExist(err) {
						t.Fatalf("unrelated model had new preference: %v", err)
					}
					continue
				}
				if err != nil {
					t.Fatal(err)
				}
				var m map[string]any
				if _, err := plist.Unmarshal(raw, &m); err != nil {
					t.Fatal(err)
				}
				if who == "mobile" && m["Unrelated"] != true {
					t.Fatal("overwrote unrelated preference")
				}
				if model == "iPhone18,2" {
					if m["CAEnableMedina"] != false {
						t.Fatalf("bad virtual display preference: %#v", m)
					}
				} else if _, ok := m["CAEnableMedina"]; ok {
					t.Fatal("changed unrelated profile")
				}
			}
		})
	}
}
