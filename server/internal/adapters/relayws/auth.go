package relayws

import (
	"errors"
	"strconv"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

func (h *Hub) pruneConsumedVouchers() {
	nowMs := h.now().UnixMilli()
	h.consumedMu.Lock()
	defer h.consumedMu.Unlock()
	for k, exp := range h.consumed {
		if nowMs > exp {
			delete(h.consumed, k)
		}
	}
}

func (h *Hub) markVoucherConsumed(tokenID string, expiresAtMs int64) bool {
	h.consumedMu.Lock()
	defer h.consumedMu.Unlock()
	if len(h.consumed) > 16384 {
		nowMs := h.now().UnixMilli()
		if nowMs-h.lastInlinePruneMs >= inlinePruneCooldown {
			h.lastInlinePruneMs = nowMs
			for k, exp := range h.consumed {
				if nowMs > exp {
					delete(h.consumed, k)
				}
			}
		}
	}
	if _, exists := h.consumed[tokenID]; exists {
		return false
	}
	h.consumed[tokenID] = expiresAtMs
	return true
}

func (h *Hub) authSuccess() *protocolv1.Envelope {
	return h.newEnvelope(&protocolv1.Envelope_RelayAuthResponse{
		RelayAuthResponse: &protocolv1.RelayAuthResponse{
			Accepted: true,
			Paired:   true,
			Detail:   "paired",
		},
	})
}

func (h *Hub) authFail(code, detail string) *protocolv1.Envelope {
	return h.newEnvelope(&protocolv1.Envelope_RelayAuthResponse{
		RelayAuthResponse: &protocolv1.RelayAuthResponse{
			Accepted:  false,
			Paired:    false,
			ErrorCode: code,
			Detail:    detail,
		},
	})
}

func (h *Hub) newEnvelope(payload *protocolv1.Envelope_RelayAuthResponse) *protocolv1.Envelope {
	seq := h.msgSeq.Add(1)
	var idBuf [24]byte
	id := append(idBuf[:0], "rly-"...)
	id = strconv.AppendUint(id, seq, 10)
	return &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       string(id),
		TimestampMs:     h.now().UnixMilli(),
		Payload:         payload,
	}
}

func mapVoucherErr(err error) string {
	switch {
	case errors.Is(err, domain.ErrVoucherExpired):
		return "voucher_expired"
	case errors.Is(err, domain.ErrVoucherMismatch):
		return "voucher_mismatch"
	default:
		return "invalid_voucher"
	}
}
