package main

import (
	"bufio"
	"compress/gzip"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httputil"
	"net/netip"
	"net/url"
	"os"
	"os/signal"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"tailscale.com/client/local"
	"tailscale.com/ipn"
	"tailscale.com/net/netmon"
	"tailscale.com/tsnet"
)

const (
	modeFunnel  = "funnel"
	modeTailnet = "tailnet"
)

var defaultFallbackDNS = []string{"223.5.5.5:53", "1.1.1.1:53", "8.8.8.8:53"}

type config struct {
	stateDir string
	target   *url.URL
	mode     string
	hostname string
	dns      []string
}

type eventPayload struct {
	Event     string `json:"event"`
	Mode      string `json:"mode,omitempty"`
	Origin    string `json:"origin,omitempty"`
	AuthURL   string `json:"auth_url,omitempty"`
	EnableURL string `json:"enable_url,omitempty"`
	Code      string `json:"code,omitempty"`
	Detail    string `json:"detail,omitempty"`
}

type stdinCommand struct {
	Cmd     string   `json:"cmd"`
	Servers []string `json:"servers,omitempty"`
}

type emitter struct {
	mu  sync.Mutex
	out io.Writer
}

func (e *emitter) send(ev eventPayload) {
	data, err := json.Marshal(ev)
	if err != nil {
		return
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	_, _ = e.out.Write(append(data, '\n'))
}

// log tells one line of how it starts, which the page for the connection shows.
func (e *emitter) log(format string, args ...any) {
	e.send(eventPayload{Event: "log", Detail: fmt.Sprintf(format, args...)})
}

type dnsRegistry struct {
	servers atomic.Pointer[[]string]
}

func newDNSRegistry(initial []string) *dnsRegistry {
	r := &dnsRegistry{}
	r.setServers(initial)
	return r
}

func normalizeDNSServers(raw []string) []string {
	seen := make(map[string]struct{}, len(raw))
	out := make([]string, 0, len(raw))
	for _, entry := range raw {
		s := strings.TrimSpace(entry)
		if s == "" {
			continue
		}
		host, port, err := net.SplitHostPort(s)
		if err != nil {
			if addr, parseErr := netip.ParseAddr(s); parseErr == nil {
				host = addr.String()
				port = "53"
			} else {
				continue
			}
		} else {
			addr, parseErr := netip.ParseAddr(host)
			if parseErr != nil || port == "" {
				continue
			}
			host = addr.String()
		}
		normalized := net.JoinHostPort(host, port)
		if _, exists := seen[normalized]; !exists {
			seen[normalized] = struct{}{}
			out = append(out, normalized)
		}
	}
	return out
}

func (r *dnsRegistry) setServers(raw []string) {
	normalized := normalizeDNSServers(raw)
	r.servers.Store(&normalized)
}

func (r *dnsRegistry) current() []string {
	ptr := r.servers.Load()
	if ptr != nil && len(*ptr) > 0 {
		return *ptr
	}
	return defaultFallbackDNS
}

func (r *dnsRegistry) installDefaultResolver() {
	dialer := &net.Dialer{Timeout: 4 * time.Second}
	net.DefaultResolver = &net.Resolver{
		PreferGo: true,
		Dial: func(ctx context.Context, network, address string) (net.Conn, error) {
			servers := r.current()
			var lastErr error
			for _, server := range servers {
				conn, err := dialer.DialContext(ctx, network, server)
				if err == nil {
					return conn, nil
				}
				lastErr = err
			}
			if lastErr == nil {
				lastErr = errors.New("no DNS servers available")
			}
			return nil, lastErr
		},
	}
}

func validateTarget(raw string) (*url.URL, error) {
	u, err := url.Parse(strings.TrimSpace(raw))
	if err != nil {
		return nil, fmt.Errorf("invalid target URL: %w", err)
	}
	if u.Scheme != "http" {
		return nil, errors.New("target scheme must be http")
	}
	if u.Hostname() != "127.0.0.1" {
		return nil, errors.New("target host must be 127.0.0.1")
	}
	if u.Port() == "" {
		return nil, errors.New("target port is required")
	}
	if u.Path != "" && u.Path != "/" {
		return nil, errors.New("target must not include a path")
	}
	u.Path = ""
	u.RawQuery = ""
	u.Fragment = ""
	return u, nil
}

func sanitizeHostname(raw string) string {
	s := strings.ToLower(strings.TrimSpace(raw))
	var b strings.Builder
	for _, r := range s {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || r == '-' {
			b.WriteRune(r)
		}
	}
	cleaned := strings.Trim(b.String(), "-")
	if cleaned == "" {
		return "droidbridge"
	}
	if len(cleaned) > 63 {
		cleaned = strings.TrimRight(cleaned[:63], "-")
	}
	if cleaned == "" {
		return "droidbridge"
	}
	return cleaned
}

func parseConfig(args []string) (config, error) {
	fs := flag.NewFlagSet("droidbridge-tsnet", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	var stateDir, targetRaw, mode, hostname, dnsRaw string
	fs.StringVar(&stateDir, "state-dir", "", "tsnet state directory")
	fs.StringVar(&targetRaw, "target", "", "loopback HTTP target")
	fs.StringVar(&mode, "mode", modeFunnel, "funnel or tailnet")
	fs.StringVar(&hostname, "hostname", "droidbridge", "tailscale node hostname")
	fs.StringVar(&dnsRaw, "dns", "", "comma-separated DNS servers")
	if err := fs.Parse(args); err != nil {
		return config{}, err
	}
	if strings.TrimSpace(stateDir) == "" {
		return config{}, errors.New("state-dir is required")
	}
	target, err := validateTarget(targetRaw)
	if err != nil {
		return config{}, err
	}
	if mode != modeFunnel && mode != modeTailnet {
		return config{}, fmt.Errorf("unsupported mode: %s", mode)
	}
	var dnsList []string
	if dnsRaw != "" {
		dnsList = strings.Split(dnsRaw, ",")
	}
	return config{
		stateDir: stateDir,
		target:   target,
		mode:     mode,
		hostname: sanitizeHostname(hostname),
		dns:      dnsList,
	}, nil
}

// newProxy forwards HTTPS requests from tsnet to the local Rust McpListener while preserving the
// public Host header required by OAuthServer.serves().
func newProxy(target *url.URL, canonicalHost string) *httputil.ReverseProxy {
	transport := &http.Transport{
		DialContext: (&net.Dialer{
			Timeout:   5 * time.Second,
			KeepAlive: 30 * time.Second,
		}).DialContext,
		MaxIdleConns: 16,
		// Shorter than the 10 s after which the listener closes an idle connection, so a call is
		// never written to one it is closing. There is no response timeout: a command may run longer
		// than any fixed one, and the caller leaving ends the request.
		IdleConnTimeout: 5 * time.Second,
	}
	return &httputil.ReverseProxy{
		Transport:     transport,
		FlushInterval: -1,
		Rewrite: func(pr *httputil.ProxyRequest) {
			pr.SetURL(target)
			host := pr.In.Host
			if host == "" {
				host = canonicalHost
			}
			pr.Out.Host = host
			pr.Out.Header.Set("X-Forwarded-Proto", "https")
		},
		ModifyResponse: compressResponse,
		ErrorHandler: func(w http.ResponseWriter, r *http.Request, _ error) {
			w.WriteHeader(http.StatusBadGateway)
		},
	}
}

// minCompressBytes skips bodies too small to gain from gzip framing.
const minCompressBytes = 1024

// compressResponse gzips JSON and HTML replies on the phone, before they cross the tunnel, whose
// round trips over a relay can take seconds; `tools/list` alone shrinks from about 120 KB to 15 KB.
func compressResponse(resp *http.Response) error {
	if resp.Request == nil || !acceptsGzip(resp.Request.Header.Get("Accept-Encoding")) {
		return nil
	}
	if resp.Header.Get("Content-Encoding") != "" || !compressibleType(resp.Header.Get("Content-Type")) {
		return nil
	}
	if resp.ContentLength >= 0 && resp.ContentLength < minCompressBytes {
		return nil
	}
	upstream := resp.Body
	reader, writer := io.Pipe()
	go func() {
		compressed := gzip.NewWriter(writer)
		_, err := io.Copy(compressed, upstream)
		if closeErr := compressed.Close(); err == nil {
			err = closeErr
		}
		_ = upstream.Close()
		_ = writer.CloseWithError(err)
	}()
	resp.Body = reader
	resp.ContentLength = -1
	resp.Header.Del("Content-Length")
	resp.Header.Set("Content-Encoding", "gzip")
	resp.Header.Add("Vary", "Accept-Encoding")
	return nil
}

func compressibleType(contentType string) bool {
	mediaType, _, _ := strings.Cut(strings.ToLower(contentType), ";")
	switch strings.TrimSpace(mediaType) {
	case "application/json", "text/html":
		return true
	}
	return false
}

// acceptsGzip reports whether an Accept-Encoding value admits gzip (RFC 9110 §12.5.3): an explicit
// gzip entry decides, and "*" stands in only when gzip is not named.
func acceptsGzip(header string) bool {
	wildcard := false
	for _, entry := range strings.Split(header, ",") {
		coding, params, _ := strings.Cut(strings.TrimSpace(entry), ";")
		coding = strings.ToLower(strings.TrimSpace(coding))
		if coding != "gzip" && coding != "*" {
			continue
		}
		quality := 1.0
		for _, param := range strings.Split(params, ";") {
			name, value, found := strings.Cut(strings.TrimSpace(param), "=")
			if found && strings.EqualFold(strings.TrimSpace(name), "q") {
				parsed, err := strconv.ParseFloat(strings.TrimSpace(value), 64)
				if err != nil {
					parsed = 0
				}
				quality = parsed
			}
		}
		if coding == "gzip" {
			return quality > 0
		}
		wildcard = quality > 0
	}
	return wildcard
}

func watchStdin(r io.Reader, dns *dnsRegistry, cancel context.CancelFunc) {
	scanner := bufio.NewScanner(r)
	scanner.Buffer(make([]byte, 0, 4096), 64*1024)
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if line == "" {
			continue
		}
		var cmd stdinCommand
		if err := json.Unmarshal([]byte(line), &cmd); err != nil {
			continue
		}
		switch cmd.Cmd {
		case "set_dns":
			dns.setServers(cmd.Servers)
		case "stop":
			cancel()
			return
		}
	}
	// Parent closed stdin (exit or crash): terminate cleanly so no orphan process survives.
	cancel()
}

func extractAuthURL(msg string) string {
	idx := strings.Index(msg, "https://")
	if idx < 0 {
		return ""
	}
	rest := msg[idx:]
	fields := strings.Fields(rest)
	if len(fields) == 0 {
		return ""
	}
	return strings.TrimRight(fields[0], ".,;)")
}

var (
	errNodeOSChanged = errors.New("tailscale node OS changed since last connection")
	errLoginExpired  = errors.New("tailscale login expired")
	errRenamed       = errors.New("tailscale changed this device's address")
)

func hasNodeOSChangedHealth(health []string) bool {
	for _, entry := range health {
		if strings.Contains(strings.ToLower(entry), "node os changed") {
			return true
		}
	}
	return false
}

func runTsnet(ctx context.Context, cfg config, emit *emitter) error {
	stateReset := false
	for {
		err := runTsnetOnce(ctx, cfg, emit)
		switch {
		case errors.Is(err, errNodeOSChanged) && !stateReset:
			// Migrating from 0.6.0 (GOOS=android) to GOOS=linux changes Hostinfo.OS; Tailscale
			// control rejects the persisted node state, so reset the state dir once and re-login.
			_ = os.RemoveAll(cfg.stateDir)
			stateReset = true
		case errors.Is(err, errLoginExpired):
			// Start over, so the owner is asked to log in again instead of being shown a
			// connection nobody can reach.
		case errors.Is(err, errRenamed):
			// Start over under the new address: a new hostname reaches the address only once the
			// control server has seen it, and the owner can rename the device in its console.
		default:
			return err
		}
	}
}

// watchNode reports once why a running node can no longer be reached under dnsName.
func watchNode(ctx context.Context, lc *local.Client, dnsName string, ended chan<- error) {
	watcher, err := lc.WatchIPNBus(ctx, ipn.NotifyInitialState|ipn.NotifyInitialStatus)
	if err != nil {
		return
	}
	defer watcher.Close()
	for {
		n, err := watcher.Next()
		if err != nil {
			return
		}
		if n.State != nil && *n.State == ipn.NeedsLogin {
			ended <- errLoginExpired
			return
		}
		name := ""
		if n.SelfChange != nil {
			name = n.SelfChange.Name
		} else if n.InitialStatus != nil && n.InitialStatus.Self != nil {
			name = n.InitialStatus.Self.DNSName
		}
		if name != "" && strings.TrimSuffix(name, ".") != dnsName {
			ended <- errRenamed
			return
		}
	}
}

const interfaceRetry = 3 * time.Second

// waitForInterfaces returns once the interfaces can be listed, or false when ctx ends first. An App
// UID may not list them itself and falls back to the routed source address, which does not exist
// before the phone has a network; tsnet asks once while starting and gives up, as after a boot.
func waitForInterfaces(ctx context.Context, list func() error, retry time.Duration) bool {
	for list() != nil {
		select {
		case <-ctx.Done():
			return false
		case <-time.After(retry):
		}
	}
	return true
}

func runTsnetOnce(ctx context.Context, cfg config, emit *emitter) error {
	if err := os.MkdirAll(cfg.stateDir, 0o700); err != nil {
		return fmt.Errorf("create state dir: %w", err)
	}
	emit.send(eventPayload{Event: "starting", Mode: cfg.mode})
	listInterfaces := func() error {
		_, err := netmon.GetInterfaceList()
		return err
	}
	emit.log("Waiting for a network")
	if !waitForInterfaces(ctx, listInterfaces, interfaceRetry) {
		return nil
	}

	var lastAuthMu sync.Mutex
	lastAuthURL := ""
	reportAuthURL := func(authURL string) {
		if authURL == "" {
			return
		}
		lastAuthMu.Lock()
		changed := authURL != lastAuthURL
		if changed {
			lastAuthURL = authURL
		}
		lastAuthMu.Unlock()
		if changed {
			emit.send(eventPayload{Event: "needs_login", Mode: cfg.mode, AuthURL: authURL})
		}
	}

	srv := &tsnet.Server{
		Dir:      cfg.stateDir,
		Hostname: cfg.hostname,
		Logf:     func(string, ...any) {},
		UserLogf: func(format string, args ...any) {
			line := fmt.Sprintf(format, args...)
			if authURL := extractAuthURL(line); authURL != "" {
				reportAuthURL(authURL)
				return
			}
			// Only its own directories and name.
			if !strings.HasPrefix(line, "tsnet ") {
				emit.log("%s", line)
			}
		},
	}
	defer func() {
		_ = srv.Close()
	}()

	emit.log("Starting Tailscale as %s", cfg.hostname)
	if err := srv.Start(); err != nil {
		return fmt.Errorf("tsnet start: %w", err)
	}

	lc, err := srv.LocalClient()
	if err != nil {
		return fmt.Errorf("tsnet local client: %w", err)
	}

	upCtx, upCancel := context.WithCancel(ctx)
	defer upCancel()
	var osChanged atomic.Bool

	go func() {
		watcher, err := lc.WatchIPNBus(upCtx, ipn.NotifyInitialState)
		if err != nil {
			return
		}
		defer watcher.Close()
		for {
			n, err := watcher.Next()
			if err != nil {
				return
			}
			if n.State != nil {
				emit.log("Tailscale state: %s", *n.State)
			}
			if n.BrowseToURL != nil && *n.BrowseToURL != "" {
				reportAuthURL(*n.BrowseToURL)
			}
			if n.Health != nil {
				if st, stErr := lc.StatusWithoutPeers(upCtx); stErr == nil && st != nil && hasNodeOSChangedHealth(st.Health) {
					osChanged.Store(true)
					upCancel()
					return
				}
			}
		}
	}()

	go func() {
		ticker := time.NewTicker(2 * time.Second)
		defer ticker.Stop()
		for {
			select {
			case <-upCtx.Done():
				return
			case <-ticker.C:
				qCtx, qCancel := context.WithTimeout(upCtx, 2*time.Second)
				st, stErr := lc.StatusWithoutPeers(qCtx)
				qCancel()
				if stErr == nil && st != nil && hasNodeOSChangedHealth(st.Health) {
					osChanged.Store(true)
					upCancel()
					return
				}
			}
		}
	}()

	status, err := srv.Up(upCtx)
	upCancel()
	if osChanged.Load() {
		return errNodeOSChanged
	}
	if err != nil {
		if ctx.Err() != nil {
			return nil
		}
		return fmt.Errorf("tsnet up: %w", err)
	}

	if status == nil || status.Self == nil {
		return errors.New("tailscale status missing self node")
	}
	dnsName := strings.TrimSuffix(status.Self.DNSName, ".")
	if dnsName == "" {
		return errors.New("tailscale MagicDNS hostname is empty; enable MagicDNS and HTTPS in Tailscale admin")
	}
	origin := "https://" + dnsName
	emit.log("Connected as %s, opening port 443", dnsName)

	var ln net.Listener
	if cfg.mode == modeFunnel {
		for {
			ln, err = srv.ListenFunnel("tcp", ":443")
			if err == nil {
				break
			}
			if ctx.Err() != nil {
				return nil
			}
			enableURL := ""
			detail := err.Error()
			qCtx, qCancel := context.WithTimeout(ctx, 5*time.Second)
			if info, qErr := lc.QueryFeature(qCtx, "funnel"); qErr == nil && info != nil {
				if info.URL != "" {
					enableURL = info.URL
				}
				if strings.TrimSpace(info.Text) != "" {
					detail = strings.TrimSpace(info.Text)
				}
			}
			qCancel()
			emit.send(eventPayload{
				Event:     "funnel_unavailable",
				Mode:      cfg.mode,
				Origin:    origin,
				EnableURL: enableURL,
				Detail:    detail,
			})
			select {
			case <-ctx.Done():
				return nil
			case <-time.After(5 * time.Second):
			}
		}
	} else {
		for {
			ln, err = srv.ListenTLS("tcp", ":443")
			if err == nil {
				break
			}
			if ctx.Err() != nil {
				return nil
			}
			enableURL := ""
			detail := err.Error()
			qCtx, qCancel := context.WithTimeout(ctx, 5*time.Second)
			if info, qErr := lc.QueryFeature(qCtx, "serve"); qErr == nil && info != nil {
				if info.URL != "" {
					enableURL = info.URL
				}
				if strings.TrimSpace(info.Text) != "" {
					detail = strings.TrimSpace(info.Text)
				}
			}
			qCancel()
			emit.send(eventPayload{
				Event:     "funnel_unavailable",
				Mode:      cfg.mode,
				Origin:    origin,
				EnableURL: enableURL,
				Detail:    detail,
			})
			select {
			case <-ctx.Done():
				return nil
			case <-time.After(5 * time.Second):
			}
		}
	}
	defer func() {
		_ = ln.Close()
	}()

	httpServer := &http.Server{
		Handler:           newProxy(cfg.target, dnsName),
		ReadHeaderTimeout: 15 * time.Second,
	}

	serveErr := make(chan error, 1)
	go func() {
		serveErr <- httpServer.Serve(ln)
	}()

	emit.send(eventPayload{Event: "running", Mode: cfg.mode, Origin: origin})

	watchCtx, stopWatch := context.WithCancel(ctx)
	defer stopWatch()
	ended := make(chan error, 1)
	go watchNode(watchCtx, lc, dnsName, ended)

	// Proactively warm up and cache the Let's Encrypt certificate in the background so the
	// first external MCP/OAuth client connection does not time out waiting on DNS-01 issuance.
	go func() {
		certCtx, certCancel := context.WithTimeout(ctx, 90*time.Second)
		defer certCancel()
		_, _, _ = lc.CertPair(certCtx, dnsName)
	}()

	select {
	case <-ctx.Done():
		shutdownCtx, cancelShutdown := context.WithTimeout(context.Background(), 2*time.Second)
		_ = httpServer.Shutdown(shutdownCtx)
		cancelShutdown()
		return nil
	case err := <-ended:
		_ = httpServer.Close()
		return err
	case err := <-serveErr:
		if err != nil && !errors.Is(err, http.ErrServerClosed) && ctx.Err() == nil {
			return fmt.Errorf("proxy serve: %w", err)
		}
		return nil
	}
}

func main() {
	emit := &emitter{out: os.Stdout}
	cfg, err := parseConfig(os.Args[1:])
	if err != nil {
		emit.send(eventPayload{Event: "error", Code: "INVALID_CONFIG", Detail: err.Error()})
		os.Exit(2)
	}

	dns := newDNSRegistry(cfg.dns)
	dns.installDefaultResolver()

	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()

	go watchStdin(os.Stdin, dns, cancel)

	if err := runTsnet(ctx, cfg, emit); err != nil {
		emit.send(eventPayload{Event: "error", Code: "TSNET_FAILED", Detail: err.Error()})
		os.Exit(1)
	}
	emit.send(eventPayload{Event: "stopped", Mode: cfg.mode})
}
