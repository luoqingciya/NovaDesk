package stunserver

import (
	"context"
	"encoding/binary"
	"errors"
	"log/slog"
	"net"
	"os"
	"sync/atomic"
)

const (
	stunHeaderSize               = 20
	stunMagicCookie       uint32 = 0x2112A442
	stunMsgBindingReq            = 0x0001
	stunMsgBindingResp           = 0x0101
	stunAttrXorMappedAddr        = 0x0020
	stunFamilyIPv4               = 0x01
	stunFamilyIPv6               = 0x02
)

// Server implements a lightweight RFC 5389 STUN Binding responder over dual-stack UDP
// so self-hosted and offline NovaDesk deployments can discover reflexive endpoints for NAT hole punching.
type Server struct {
	addr          string
	logger        *slog.Logger
	requestsTotal atomic.Uint64
}

func (s *Server) RequestsTotal() uint64 {
	if s == nil {
		return 0
	}
	return s.requestsTotal.Load()
}

func New(addr string, logger *slog.Logger) *Server {
	if logger == nil {
		logger = slog.New(slog.NewJSONHandler(os.Stdout, nil))
	}
	return &Server{addr: addr, logger: logger}
}

func (s *Server) Run(ctx context.Context) error {
	pc, err := net.ListenPacket("udp", s.addr)
	if err != nil {
		return err
	}
	return s.ServePacketConn(ctx, pc)
}

func (s *Server) ServePacketConn(ctx context.Context, pc net.PacketConn) error {
	defer pc.Close()
	go func() {
		<-ctx.Done()
		_ = pc.Close()
	}()

	s.logger.Info("stun responder listening", "addr", pc.LocalAddr().String())
	buf := make([]byte, 1500)
	for {
		n, remoteAddr, err := pc.ReadFrom(buf)
		if err != nil {
			if ctx.Err() != nil || errors.Is(err, net.ErrClosed) {
				return nil
			}
			s.logger.Warn("stun read error", "error", err)
			continue
		}
		udpAddr, ok := remoteAddr.(*net.UDPAddr)
		if !ok {
			continue
		}
		resp, ok := BuildBindingResponse(buf[:n], udpAddr)
		if !ok {
			continue
		}
		s.requestsTotal.Add(1)
		if _, writeErr := pc.WriteTo(resp, remoteAddr); writeErr != nil && ctx.Err() == nil {
			s.logger.Debug("stun write error", "error", writeErr)
		}
	}
}

// BuildBindingResponse parses an RFC 5389 STUN Binding Request and builds a Binding Success Response
// containing an XOR-MAPPED-ADDRESS attribute for the sender's observed IPv4 or IPv6 endpoint.
func BuildBindingResponse(req []byte, sender *net.UDPAddr) ([]byte, bool) {
	if sender == nil || len(req) < stunHeaderSize {
		return nil, false
	}
	msgType := binary.BigEndian.Uint16(req[0:2])
	msgLen := int(binary.BigEndian.Uint16(req[2:4]))
	cookie := binary.BigEndian.Uint32(req[4:8])
	if msgType != stunMsgBindingReq || cookie != stunMagicCookie {
		return nil, false
	}
	if stunHeaderSize+msgLen > len(req) {
		return nil, false
	}

	txID := req[8:20]
	port := uint16(sender.Port)
	xPort := port ^ uint16(stunMagicCookie>>16)

	var attrLen int
	var out []byte
	if ip4 := sender.IP.To4(); ip4 != nil {
		attrLen = 12 // 4-byte attr header + 8-byte IPv4 body
		out = make([]byte, stunHeaderSize+attrLen)
		binary.BigEndian.PutUint16(out[stunHeaderSize:stunHeaderSize+2], stunAttrXorMappedAddr)
		binary.BigEndian.PutUint16(out[stunHeaderSize+2:stunHeaderSize+4], 8)
		out[stunHeaderSize+4] = 0
		out[stunHeaderSize+5] = stunFamilyIPv4
		binary.BigEndian.PutUint16(out[stunHeaderSize+6:stunHeaderSize+8], xPort)
		var cookieBytes [4]byte
		binary.BigEndian.PutUint32(cookieBytes[:], stunMagicCookie)
		for i := 0; i < 4; i++ {
			out[stunHeaderSize+8+i] = ip4[i] ^ cookieBytes[i]
		}
	} else if ip6 := sender.IP.To16(); ip6 != nil {
		attrLen = 24 // 4-byte attr header + 20-byte IPv6 body
		out = make([]byte, stunHeaderSize+attrLen)
		binary.BigEndian.PutUint16(out[stunHeaderSize:stunHeaderSize+2], stunAttrXorMappedAddr)
		binary.BigEndian.PutUint16(out[stunHeaderSize+2:stunHeaderSize+4], 20)
		out[stunHeaderSize+4] = 0
		out[stunHeaderSize+5] = stunFamilyIPv6
		binary.BigEndian.PutUint16(out[stunHeaderSize+6:stunHeaderSize+8], xPort)
		var mask [16]byte
		copy(mask[0:4], req[4:8]) // magic cookie
		copy(mask[4:16], txID)
		for i := 0; i < 16; i++ {
			out[stunHeaderSize+8+i] = ip6[i] ^ mask[i]
		}
	} else {
		return nil, false
	}

	binary.BigEndian.PutUint16(out[0:2], stunMsgBindingResp)
	binary.BigEndian.PutUint16(out[2:4], uint16(attrLen))
	binary.BigEndian.PutUint32(out[4:8], stunMagicCookie)
	copy(out[8:20], txID)
	return out, true
}
