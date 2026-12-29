package relayws

import (
	"io"
	"sync"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

const (
	baseFrameBufSize = 64 * 1024
	writeRefreshStep = writeTimeout / 4
)

var relayTierSizes = [...]int{
	256 * 1024,
	1024 * 1024,
	maxRelayPacket,
}

var (
	baseFramePool = sync.Pool{
		New: func() any {
			b := make([]byte, baseFrameBufSize)
			return &b
		},
	}
	spillFramePools = [len(relayTierSizes)]sync.Pool{
		{New: func() any { b := make([]byte, relayTierSizes[0]); return &b }},
		{New: func() any { b := make([]byte, relayTierSizes[1]); return &b }},
		{New: func() any { b := make([]byte, relayTierSizes[2]); return &b }},
	}
)

func borrowBaseFrameBuf() *[]byte {
	return baseFramePool.Get().(*[]byte)
}

func releaseBaseFrameBuf(p *[]byte) {
	if p != nil && cap(*p) == baseFrameBufSize {
		baseFramePool.Put(p)
	}
}

func borrowSpillBuf(tier int) *[]byte {
	return spillFramePools[tier].Get().(*[]byte)
}

func releaseSpillBuf(tier int, p *[]byte) {
	if tier >= 0 && tier < len(spillFramePools) && p != nil && cap(*p) == relayTierSizes[tier] {
		spillFramePools[tier].Put(p)
	}
}

// readRelayFrame reads one binary WebSocket message using the warm 64 KiB base buffer
// on the fast path, spilling into pooled larger tiers only for oversized keyframes.
// If spilled != nil, the caller must call releaseSpillBuf(tier, spilled) once done with frame.
func readRelayFrame(reader io.Reader, base []byte) (frame []byte, spilled *[]byte, tier int, err error) {
	buf := base[:cap(base)]
	total := 0
	tier = -1

	for {
		if total == len(buf) {
			nextTier := tier + 1
			if nextTier >= len(relayTierSizes) {
				// Let gorilla's limitReader report ErrReadLimit if more bytes follow,
				// or io.EOF if the frame is exactly maxRelayPacket bytes.
				var probe [1]byte
				n, rerr := reader.Read(probe[:])
				if n == 0 && rerr == io.EOF {
					return buf[:total], spilled, tier, nil
				}
				if rerr != nil {
					releaseSpillBuf(tier, spilled)
					return nil, nil, -1, rerr
				}
				releaseSpillBuf(tier, spilled)
				return nil, nil, -1, websocket.ErrReadLimit
			}
			// Peek whether we are already at EOF before promoting to a larger tier.
			nextSpill := borrowSpillBuf(nextTier)
			nextBuf := (*nextSpill)[:cap(*nextSpill)]
			n, rerr := reader.Read(nextBuf[total:])
			if n == 0 && rerr == io.EOF {
				releaseSpillBuf(nextTier, nextSpill)
				return buf[:total], spilled, tier, nil
			}
			if rerr != nil && rerr != io.EOF {
				releaseSpillBuf(nextTier, nextSpill)
				releaseSpillBuf(tier, spilled)
				return nil, nil, -1, rerr
			}
			copy(nextBuf[:total], buf[:total])
			releaseSpillBuf(tier, spilled)
			buf = nextBuf
			spilled = nextSpill
			tier = nextTier
			total += n
			if rerr == io.EOF {
				return buf[:total], spilled, tier, nil
			}
			continue
		}

		n, rerr := reader.Read(buf[total:])
		total += n
		if rerr == io.EOF {
			return buf[:total], spilled, tier, nil
		}
		if rerr != nil {
			releaseSpillBuf(tier, spilled)
			return nil, nil, -1, rerr
		}
	}
}

// relayConn wraps a single peer WebSocket. Pre-auth writes are strictly single-goroutine;
// after awaitBothAuthed, only the paired peer's forwarding loop calls sendBinary, while
// pings use gorilla's concurrency-safe WriteControl, eliminating writeMu from the hot path.
type relayConn struct {
	ws               *websocket.Conn
	role             domain.RelayRole
	lastWriteRefresh time.Time
}

func (c *relayConn) sendEnvelope(env *protocolv1.Envelope, now time.Time) error {
	var stackBuf [256]byte
	raw, err := protocol.AppendTrustedEnvelope(stackBuf[:0], env)
	if err != nil {
		return err
	}
	c.lastWriteRefresh = now
	_ = c.ws.SetWriteDeadline(now.Add(writeTimeout))
	return c.ws.WriteMessage(websocket.BinaryMessage, raw)
}

func (c *relayConn) sendBinary(raw []byte, now time.Time) error {
	if c.lastWriteRefresh.IsZero() || now.Sub(c.lastWriteRefresh) >= writeRefreshStep {
		c.lastWriteRefresh = now
		_ = c.ws.SetWriteDeadline(now.Add(writeTimeout))
	}
	return c.ws.WriteMessage(websocket.BinaryMessage, raw)
}

func (c *relayConn) sendPing(now time.Time) error {
	return c.ws.WriteControl(websocket.PingMessage, nil, now.Add(writeTimeout))
}
