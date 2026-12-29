package wsserver

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

func (h *Hub) handleHello(conn *clientConn, state *connSessionState, hello *protocolv1.Hello) {
	accepted := hello.MinProtocolVersion <= protocol.ProtocolVersionV1 &&
		hello.MaxProtocolVersion >= protocol.ProtocolVersionV1
	if accepted {
		state.nonce = randomNonce()
		state.helloDone = true
	}
	selected := protocol.ProtocolVersionV1
	if !accepted {
		selected = 0
	}
	_ = conn.sendEnvelope(h.newEnvelope(&protocolv1.Envelope_HelloAck{
		HelloAck: &protocolv1.HelloAck{
			SelectedProtocolVersion: selected,
			Accepted:                accepted,
			ServerVersion:           h.version,
			ChallengeNonce:          state.nonce,
		},
	}))
}

func (h *Hub) handleRegister(
	ctx context.Context,
	conn *clientConn,
	state *connSessionState,
	msgID string,
	req *protocolv1.RegisterRequest,
	pongWait time.Duration,
	lastReadRefresh *time.Time,
) bool {
	if state.deviceID != "" {
		return false
	}
	if !state.helloDone {
		_ = conn.sendEnvelope(h.errorNotice(msgID, "", "handshake_required", "send hello before register"))
		return true
	}
	if req.Nonce != state.nonce {
		_ = conn.sendEnvelope(h.registerFail("invalid_nonce"))
		return true
	}
	caps, capErr := protocol.CapabilitiesFromPB(req.Capabilities)
	if capErr != nil {
		_ = conn.sendEnvelope(h.registerFail("invalid_capabilities"))
		return true
	}
	if proofErr := domain.VerifyRegisterProof(req.PublicKey, req.ProofSignature, req.DeviceId, req.Nonce); proofErr != nil {
		_ = conn.sendEnvelope(h.registerFail(mapDomainErrorCode(proofErr)))
		return true
	}

	devLock := h.deviceLock(req.DeviceId)
	devLock.Lock()
	if h.closing.Load() {
		devLock.Unlock()
		return false
	}
	if conn.presence {
		caps.CanControl = false
		caps.CanHost = true
		if existing, ok, err := h.svc.GetLease(ctx, req.DeviceId); err != nil || (ok && existing.IsActive(h.svc.Now())) {
			devLock.Unlock()
			_ = conn.sendEnvelope(h.registerFail("device_in_use"))
			return false
		}
	}
	lease, regErr := h.svc.Register(ctx, req.DeviceId, req.PublicKey, caps)
	var prev *clientConn
	if regErr == nil {
		var bound bool
		prev, bound = h.setConn(lease.DeviceID, conn)
		if !bound {
			_, _ = h.svc.Unregister(context.Background(), lease.DeviceID)
			devLock.Unlock()
			return false
		}
		state.deviceID = lease.DeviceID
	}
	devLock.Unlock()

	// Close evicted socket outside locks so slow kernel close syscalls never stall other devices.
	if prev != nil && prev != conn {
		_ = prev.ws.Close()
	}

	if regErr != nil {
		_ = conn.sendEnvelope(h.registerFail(mapDomainErrorCode(regErr)))
		return true
	}
	now := time.Now()
	*lastReadRefresh = now
	_ = conn.ws.SetReadDeadline(now.Add(pongWait))
	_ = conn.sendEnvelope(h.newEnvelope(&protocolv1.Envelope_RegisterResponse{
		RegisterResponse: &protocolv1.RegisterResponse{
			Accepted:        true,
			LeaseTtlSeconds: uint32(h.svc.LeaseTTL().Seconds()),
		},
	}))
	return true
}

func (h *Hub) handleHeartbeat(
	ctx context.Context,
	conn *clientConn,
	deviceID string,
	msgID string,
	req *protocolv1.HeartbeatRequest,
) bool {
	if deviceID == "" || req.DeviceId != deviceID {
		_ = conn.sendEnvelope(h.errorNotice(msgID, "", "unauthorized", "device must register first"))
		return true
	}
	if conn.evicted.Load() {
		return false
	}
	if dupErr := h.svc.CheckDuplicateMessage(ctx, deviceID, msgID); dupErr != nil {
		_ = conn.sendEnvelope(h.errorNotice(msgID, "", "duplicate_message", dupErr.Error()))
		return true
	}

	devLock := h.deviceLock(deviceID)
	devLock.Lock()
	if conn.evicted.Load() || h.connection(deviceID) != conn {
		devLock.Unlock()
		return false
	}
	_, hbErr := h.svc.Heartbeat(ctx, deviceID)
	devLock.Unlock()

	if hbErr != nil {
		_ = conn.sendEnvelope(h.errorNotice(msgID, "", mapDomainErrorCode(hbErr), hbErr.Error()))
		return true
	}
	_ = conn.sendEnvelope(h.newEnvelope(&protocolv1.Envelope_HeartbeatResponse{
		HeartbeatResponse: &protocolv1.HeartbeatResponse{
			LeaseTtlSeconds: uint32(h.svc.LeaseTTL().Seconds()),
			ServerTimeMs:    h.svc.Now().UnixMilli(),
		},
	}))
	return true
}

func randomNonce() string {
	var raw [16]byte
	_, _ = rand.Read(raw[:])
	var out [32]byte
	hex.Encode(out[:], raw[:])
	return string(out[:])
}
