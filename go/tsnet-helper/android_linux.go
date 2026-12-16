//go:build linux

package main

// Opt into Tailscale's official Android standalone binary support: avoids Android's blocked
// NETLINK_ROUTE net.Interfaces() under app UIDs and wires Android CA roots / DNS fallback.
import _ "tailscale.com/feature/androidbin"
