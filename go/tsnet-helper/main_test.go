package main

import (
	"compress/gzip"
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"
)

func TestValidateTargetRejectsNonLoopback(t *testing.T) {
	if _, err := validateTarget("http://127.0.0.1:8765"); err != nil {
		t.Fatalf("expected valid loopback target, got %v", err)
	}
	for _, bad := range []string{
		"https://127.0.0.1:8765",
		"http://192.168.1.2:8765",
		"http://localhost:8765",
		"http://127.0.0.1",
		"http://127.0.0.1:8765/mcp",
	} {
		if _, err := validateTarget(bad); err == nil {
			t.Fatalf("expected error for target %q", bad)
		}
	}
}

func TestReverseProxyPreservesHostAndForwardsBody(t *testing.T) {
	var gotHost, gotProto, gotPath, gotBody string
	backend := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotHost = r.Host
		gotProto = r.Header.Get("X-Forwarded-Proto")
		gotPath = r.URL.Path
		b, _ := io.ReadAll(r.Body)
		gotBody = string(b)
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write([]byte(`{"ok":true}`))
	}))
	defer backend.Close()

	targetURL, err := url.Parse(backend.URL)
	if err != nil {
		t.Fatalf("parse backend url: %v", err)
	}
	proxy := newProxy(targetURL, "droidbridge.tail123.ts.net")

	req := httptest.NewRequest(http.MethodPost, "https://droidbridge.tail123.ts.net/mcp", strings.NewReader(`{"jsonrpc":"2.0"}`))
	req.Host = "droidbridge.tail123.ts.net"
	rec := httptest.NewRecorder()
	proxy.ServeHTTP(rec, req)

	if rec.Code != http.StatusOK {
		t.Fatalf("expected 200, got %d", rec.Code)
	}
	if gotHost != "droidbridge.tail123.ts.net" {
		t.Fatalf("expected preserved Host header, got %q", gotHost)
	}
	if gotProto != "https" {
		t.Fatalf("expected X-Forwarded-Proto=https, got %q", gotProto)
	}
	if gotPath != "/mcp" {
		t.Fatalf("expected /mcp, got %q", gotPath)
	}
	if gotBody != `{"jsonrpc":"2.0"}` {
		t.Fatalf("unexpected forwarded body: %q", gotBody)
	}
}

func TestDNSRegistryNormalizesAndUpdatesAtomically(t *testing.T) {
	reg := newDNSRegistry(nil)
	if len(reg.current()) != len(defaultFallbackDNS) {
		t.Fatalf("expected fallback DNS list, got %v", reg.current())
	}
	reg.setServers([]string{"1.1.1.1", "223.5.5.5:53", "invalid-host", "1.1.1.1:53", "2400:3200::1"})
	got := reg.current()
	want := []string{"1.1.1.1:53", "223.5.5.5:53", "[2400:3200::1]:53"}
	if len(got) != len(want) {
		t.Fatalf("got %v, want %v", got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("got[%d]=%q, want %q", i, got[i], want[i])
		}
	}
}

func TestStdinCommandsUpdateDNSAndCancelOnStopOrEOF(t *testing.T) {
	reg := newDNSRegistry(nil)
	ctx, cancel := context.WithCancel(context.Background())
	input := strings.NewReader("{\"cmd\":\"set_dns\",\"servers\":[\"8.8.4.4\"]}\n{\"cmd\":\"stop\"}\n")
	watchStdin(input, reg, cancel)
	if ctx.Err() == nil {
		t.Fatal("expected context cancellation on stop command")
	}
	if got := reg.current(); len(got) != 1 || got[0] != "8.8.4.4:53" {
		t.Fatalf("unexpected DNS after set_dns: %v", got)
	}

	ctx2, cancel2 := context.WithCancel(context.Background())
	watchStdin(strings.NewReader(""), reg, cancel2)
	if ctx2.Err() == nil {
		t.Fatal("expected context cancellation on stdin EOF")
	}
}

func TestExtractAuthURL(t *testing.T) {
	got := extractAuthURL("To start this tsnet server, go to: https://login.tailscale.com/a/abc12345.")
	if got != "https://login.tailscale.com/a/abc12345" {
		t.Fatalf("got %q", got)
	}
	if got := extractAuthURL("no url here"); got != "" {
		t.Fatalf("expected empty, got %q", got)
	}
}

func TestProxyGzipsLargeJSONOnlyForClientsThatAcceptIt(t *testing.T) {
	payload := `{"tools":"` + strings.Repeat("x", 4096) + `"}`
	backend := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(payload))
	}))
	defer backend.Close()
	targetURL, err := url.Parse(backend.URL)
	if err != nil {
		t.Fatalf("parse backend url: %v", err)
	}
	proxy := newProxy(targetURL, "droidbridge.tail123.ts.net")

	call := func(acceptEncoding string) *httptest.ResponseRecorder {
		req := httptest.NewRequest(http.MethodPost, "https://droidbridge.tail123.ts.net/mcp", strings.NewReader(`{}`))
		if acceptEncoding != "" {
			req.Header.Set("Accept-Encoding", acceptEncoding)
		}
		rec := httptest.NewRecorder()
		proxy.ServeHTTP(rec, req)
		return rec
	}

	zipped := call("br, gzip;q=0.8")
	if zipped.Header().Get("Content-Encoding") != "gzip" {
		t.Fatalf("expected gzip, got headers %v", zipped.Header())
	}
	reader, err := gzip.NewReader(zipped.Body)
	if err != nil {
		t.Fatalf("gzip reader: %v", err)
	}
	decoded, err := io.ReadAll(reader)
	if err != nil || string(decoded) != payload {
		t.Fatalf("decoded body mismatch (err %v)", err)
	}
	if zipped.Body.Len() >= len(payload) {
		t.Fatalf("compressed body %d is not smaller than %d", zipped.Body.Len(), len(payload))
	}

	for _, refused := range []string{"", "identity", "gzip;q=0", "gzip;q=0, *", "*;q=0"} {
		plain := call(refused)
		if plain.Header().Get("Content-Encoding") != "" || plain.Body.String() != payload {
			t.Fatalf("Accept-Encoding %q must get the body unchanged", refused)
		}
	}
}

func TestStartWaitsUntilInterfacesCanBeListed(t *testing.T) {
	calls := 0
	offlineTwice := func() error {
		calls++
		if calls < 3 {
			return errors.New("netlinkrib: permission denied")
		}
		return nil
	}
	if !waitForInterfaces(context.Background(), offlineTwice, time.Millisecond) || calls != 3 {
		t.Fatalf("did not wait for the network: %d calls", calls)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if waitForInterfaces(ctx, func() error { return errors.New("offline") }, time.Hour) {
		t.Fatal("a stopped helper kept waiting")
	}
}
