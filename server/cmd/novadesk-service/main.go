// novadesk-service maintains presence only. It has no capture, input or relay path.
package main

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"log"
	"net/url"
	"os"
	"path/filepath"
	"runtime"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	pb "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

type identity struct {
	ID         string `json:"device_id"`
	Seed       string `json:"keypair_seed_hex"`
	URL        string `json:"signal_url"`
	Unattended struct {
		Enabled bool `json:"enabled"`
	} `json:"unattended"`
}

func load(path string) (identity, error) {
	var cfg identity
	f, err := os.Open(path)
	if err != nil {
		return identity{}, err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Size() > 4<<20 || (runtime.GOOS != "windows" && info.Mode().Perm()&0077 != 0) {
		return identity{}, errors.New("expected a private desktop configuration file")
	}
	if err = json.NewDecoder(f).Decode(&cfg); err != nil {
		return identity{}, errors.New("invalid desktop configuration")
	}
	seed, err := hex.DecodeString(cfg.Seed)
	if err != nil || len(seed) != ed25519.SeedSize || domain.ValidateDeviceID(cfg.ID) != nil {
		return identity{}, errors.New("invalid desktop identity")
	}
	u, err := url.Parse(cfg.URL)
	if err != nil || u.Hostname() == "" || u.User != nil || u.Fragment != "" || (u.Scheme != "wss" && u.Scheme != "ws") {
		return identity{}, errors.New("invalid signaling URL")
	}
	return cfg, nil
}

var busy = errors.New("desktop or another service is online")

// Each exchange is bounded and has a unique ID across desktop/service handoffs.
func exchange(ws *websocket.Conn, req *pb.Envelope, timeout time.Duration) (*pb.Envelope, error) {
	req.ProtocolVersion = protocol.ProtocolVersionV1
	req.TimestampMs = time.Now().UnixMilli()
	req.MessageId = "presence-" + rand.Text()
	data, err := protocol.EncodeEnvelope(req)
	if err != nil {
		return nil, err
	}
	deadline := time.Now().Add(timeout)
	ws.SetWriteDeadline(deadline)
	if err = ws.WriteMessage(websocket.BinaryMessage, data); err != nil {
		return nil, err
	}
	ws.SetReadDeadline(deadline)
	kind, data, err := ws.ReadMessage()
	if err != nil {
		return nil, err
	}
	if kind != websocket.BinaryMessage {
		return nil, errors.New("unexpected signaling frame")
	}
	return protocol.DecodeAndValidateEnvelope(data)
}

func register(ctx context.Context, cfg identity) (*websocket.Conn, time.Duration, error) {
	dialer := websocket.Dialer{HandshakeTimeout: 8 * time.Second, Subprotocols: []string{protocol.PresenceProtocol}}
	ws, _, err := dialer.DialContext(ctx, cfg.URL, nil)
	if err != nil {
		return nil, 0, err
	}
	stop := context.AfterFunc(ctx, func() { ws.Close() })
	defer stop()
	registered := false
	defer func() {
		if !registered {
			ws.Close()
		}
	}()
	if ws.Subprotocol() != protocol.PresenceProtocol {
		return nil, 0, errors.New("hub does not support presence")
	}
	ws.SetReadLimit(64 << 10)
	ack, err := exchange(ws, &pb.Envelope{Payload: &pb.Envelope_Hello{Hello: &pb.Hello{
		MinProtocolVersion: 1, MaxProtocolVersion: 1, ClientVersion: "novadesk-service/1",
	}}}, 5*time.Second)
	if err != nil {
		return nil, 0, err
	}
	nonce := ack.GetHelloAck().GetChallengeNonce()
	if !ack.GetHelloAck().GetAccepted() || nonce == "" {
		return nil, 0, errors.New("hello rejected")
	}
	seed, err := hex.DecodeString(cfg.Seed)
	if err != nil || len(seed) != ed25519.SeedSize {
		return nil, 0, errors.New("invalid seed")
	}
	key := ed25519.NewKeyFromSeed(seed)
	response, err := exchange(ws, &pb.Envelope{Payload: &pb.Envelope_RegisterRequest{RegisterRequest: &pb.RegisterRequest{
		DeviceId: cfg.ID, PublicKey: key.Public().(ed25519.PublicKey), Nonce: nonce,
		ProofSignature: ed25519.Sign(key, protocol.RegisterTranscript(cfg.ID, nonce)),
		Capabilities:   &pb.DeviceCapabilities{Platform: runtime.GOOS, CanHost: true},
	}}}, 5*time.Second)
	if err != nil {
		return nil, 0, err
	}
	result := response.GetRegisterResponse()
	if result.GetErrorCode() == "device_in_use" {
		return nil, 0, busy
	}
	if !result.GetAccepted() || result.GetLeaseTtlSeconds() == 0 {
		return nil, 0, errors.New("presence registration rejected")
	}
	registered = true
	return ws, time.Duration(result.GetLeaseTtlSeconds()) * time.Second / 3, nil
}

func maintain(ctx context.Context, cfg identity, online func()) error {
	ws, interval, err := register(ctx, cfg)
	if err != nil {
		return err
	}
	defer ws.Close()
	stop := context.AfterFunc(ctx, func() { ws.Close() })
	defer stop()
	online()
	ticker := time.NewTicker(min(interval, 5*time.Second))
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-ticker.C:
			reply, err := exchange(ws, &pb.Envelope{Payload: &pb.Envelope_HeartbeatRequest{
				HeartbeatRequest: &pb.HeartbeatRequest{DeviceId: cfg.ID},
			}}, min(interval, 5*time.Second))
			if err != nil {
				return err
			}
			if reply.GetHeartbeatResponse() == nil {
				return errors.New("lease lost")
			}
		}
	}
}

func supervise(ctx context.Context, cfg identity) {
	delay := time.Second
	for ctx.Err() == nil {
		err := maintain(ctx, cfg, func() { log.Print("presence online"); delay = time.Second })
		if ctx.Err() != nil {
			return
		}
		if errors.Is(err, busy) {
			delay = 5 * time.Second
		} else {
			// Avoid logging server URLs, secrets, or untrusted error text.
			log.Print("presence unavailable, retrying")
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(delay):
		}
		delay = min(delay*2, 30*time.Second)
	}
}

func start(parent context.Context, cfg identity) func() {
	ctx, cancel := context.WithCancel(parent)
	done := make(chan struct{})
	go func() { defer close(done); supervise(ctx, cfg) }()
	return func() { cancel(); <-done }
}

// Stop the old connection before reloading a changed identity or policy.
func run(ctx context.Context, path string) {
	var current identity
	stop := func() {}
	defer func() { stop() }()
	ticker := time.NewTicker(time.Second)
	defer ticker.Stop()
	for {
		cfg, err := load(path)
		if err != nil || !cfg.Unattended.Enabled {
			cfg = identity{}
		}
		if cfg != current {
			stop()
			stop = func() {}
			current = cfg
			if cfg.Unattended.Enabled {
				stop = start(ctx, cfg)
			} else {
				log.Print("presence paused")
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}

var version = "dev"

func main() {
	showVersion := flag.Bool("version", false, "print service version and exit")
	path := flag.String("config", "", "absolute path to the desktop config.json")
	desktop := flag.Bool("desktop-config", false, "use the current desktop user configuration")
	check := flag.Bool("check", false, "validate configuration without connecting")
	flag.Parse()
	if *showVersion {
		fmt.Println(version)
		return
	}
	if *desktop && *path == "" {
		dir, err := os.UserConfigDir()
		if err != nil {
			log.Fatal(err)
		}
		*path = filepath.Join(dir, "cn.luoqingciya.NovaDesk."+runtime.GOOS, "config.json")
	}
	if !filepath.IsAbs(*path) {
		log.Fatal("--config requires an absolute path")
	}
	if *check {
		cfg, err := load(*path)
		if err != nil {
			log.Fatal(err)
		}
		fmt.Printf("Device %s, unattended enabled: %t\n", cfg.ID, cfg.Unattended.Enabled)
		return
	}
	if err := serve(*path); err != nil {
		log.Fatal(err)
	}
}
