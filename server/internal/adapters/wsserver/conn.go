package wsserver

import (
	"io"
	"sync"
	"sync/atomic"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

const (
	wsReadBufInitCap  = 4 * 1024
	wsReadBufMaxPool  = 16 * 1024
	wsWriteBufInitCap = 512
	wsWriteBufMaxPool = 16 * 1024
)

var (
	wsReadBufPool = sync.Pool{
		New: func() any {
			b := make([]byte, 0, wsReadBufInitCap)
			return &b
		},
	}
	wsWriteBufPool = sync.Pool{
		New: func() any {
			b := make([]byte, 0, wsWriteBufInitCap)
			return &b
		},
	}
)

type clientConn struct {
	desktop  desktopTicket
	presence bool
	evicted  atomic.Bool
	ws       *websocket.Conn
	writeMu  sync.Mutex
}

func (c *clientConn) sendEnvelope(env *protocolv1.Envelope) error {
	return c.sendEnvelopeWithTimeout(env, writeTimeout)
}

func (c *clientConn) sendEnvelopeWithTimeout(env *protocolv1.Envelope, timeout time.Duration) error {
	bufPtr := wsWriteBufPool.Get().(*[]byte)
	raw, err := protocol.AppendTrustedEnvelope((*bufPtr)[:0], env)
	if err != nil {
		if cap(*bufPtr) <= wsWriteBufMaxPool {
			*bufPtr = (*bufPtr)[:0]
			wsWriteBufPool.Put(bufPtr)
		}
		return err
	}
	sendErr := c.sendRawWithTimeout(raw, timeout)
	if cap(raw) <= wsWriteBufMaxPool {
		*bufPtr = raw[:0]
		wsWriteBufPool.Put(bufPtr)
	}
	return sendErr
}

func (c *clientConn) sendRawWithTimeout(raw []byte, timeout time.Duration) error {
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_ = c.ws.SetWriteDeadline(time.Now().Add(timeout))
	return c.ws.WriteMessage(websocket.BinaryMessage, raw)
}

func (c *clientConn) sendPing() error {
	return c.ws.WriteControl(websocket.PingMessage, nil, time.Now().Add(writeTimeout))
}

func readWSFrame(ws *websocket.Conn) (msgType int, data []byte, release func(), err error) {
	mType, reader, err := ws.NextReader()
	if err != nil {
		return 0, nil, nil, err
	}
	if mType != websocket.BinaryMessage {
		_, _ = io.Copy(io.Discard, reader)
		return mType, nil, func() {}, nil
	}

	bufPtr := wsReadBufPool.Get().(*[]byte)
	buf := (*bufPtr)[:cap(*bufPtr)]
	total := 0
	for {
		if total == len(buf) {
			nextCap := len(buf) * 2
			if nextCap > maxMessageSize {
				nextCap = maxMessageSize
			}
			if nextCap == len(buf) {
				// Probe for EOF or gorilla ErrReadLimit at exact maxMessageSize boundary.
				var probe [1]byte
				n, rerr := reader.Read(probe[:])
				if n == 0 && rerr == io.EOF {
					break
				}
				if cap(*bufPtr) <= wsReadBufMaxPool {
					*bufPtr = (*bufPtr)[:0]
					wsReadBufPool.Put(bufPtr)
				}
				if rerr != nil {
					return 0, nil, nil, rerr
				}
				return 0, nil, nil, websocket.ErrReadLimit
			}
			grown := make([]byte, nextCap)
			copy(grown, buf[:total])
			buf = grown
		}
		n, rerr := reader.Read(buf[total:])
		total += n
		if rerr == io.EOF {
			break
		}
		if rerr != nil {
			if cap(buf) <= wsReadBufMaxPool {
				*bufPtr = buf[:0]
				wsReadBufPool.Put(bufPtr)
			}
			return 0, nil, nil, rerr
		}
	}

	return mType, buf[:total], func() {
		if cap(buf) <= wsReadBufMaxPool {
			*bufPtr = buf[:0]
			wsReadBufPool.Put(bufPtr)
		}
	}, nil
}
