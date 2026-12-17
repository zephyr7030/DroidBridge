//go:build linux

package main

import (
	"os"
	"strings"

	// Opt into Tailscale's official Android standalone binary support: avoids Android's blocked
	// NETLINK_ROUTE net.Interfaces() under app UIDs and wires Android CA roots / DNS fallback.
	_ "tailscale.com/feature/androidbin"
	"tailscale.com/net/netns"
)

func init() {
	// tsnet is userspace-only (no kernel TUN), so routing-loop avoidance is unnecessary.
	// On Android under GOOS=linux, netns_linux falls back to SO_BINDTODEVICE("lo") when
	// SO_MARK and NETLINK_ROUTE are denied, which blackholes all outbound sockets.
	netns.SetEnabled(false)

	// Android 14+ moved updatable system CA roots to Conscrypt APEX; androidbin sets
	// SSL_CERT_DIR only to /system/etc/security/cacerts. Include both when present.
	const apexCerts = "/apex/com.android.conscrypt/cacerts"
	const systemCerts = "/system/etc/security/cacerts"
	if os.Getenv("SSL_CERT_FILE") != "" {
		return
	}
	fi, err := os.Stat(apexCerts)
	if err != nil || !fi.IsDir() {
		return
	}
	cur := os.Getenv("SSL_CERT_DIR")
	if cur == "" {
		if sfi, serr := os.Stat(systemCerts); serr == nil && sfi.IsDir() {
			_ = os.Setenv("SSL_CERT_DIR", apexCerts+":"+systemCerts)
		} else {
			_ = os.Setenv("SSL_CERT_DIR", apexCerts)
		}
		return
	}
	if !strings.Contains(cur, apexCerts) {
		_ = os.Setenv("SSL_CERT_DIR", apexCerts+":"+cur)
	}
}
