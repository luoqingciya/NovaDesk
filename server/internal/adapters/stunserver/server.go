package stunserver

import (
	"context"
	"encoding/binary"
	"errors"
	"log/slog"
	"net"
	"net/netip"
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

func (s *Server) Listen() (net.PacketConn, error) {
	return net.ListenPacket("udp", s.addr)
}

func (s *Server) Run(ctx context.Context) error {
	pc, err := s.Listen()
	if err != nil {
		return err
	}
	return s.ServePacketConn(ctx, pc)
}

func (s *Server) ServePacketConn(ctx context.Context, pc net.PacketConn) error {
	defer pc.Close()
	stop := context.AfterFunc(ctx, func() {
		_ = pc.Close()
	})
	defer stop()

	s.logger.Info("stun responder listening", "addr", pc.LocalAddr().String())
	buf := make([]byte, 1500)
	var respBuf [stunHeaderSize + 24]byte

	if udpConn, ok := pc.(*net.UDPConn); ok {
		for {
			n, remote, err := udpConn.ReadFromUDPAddrPort(buf)
			if err != nil {
				if ctx.Err() != nil || errors.Is(err, net.ErrClosed) {
					return nil
				}
				s.logger.Warn("stun read error", "error", err)
				continue
			}
			rn, valid := writeBindingResponseAddrPort(respBuf[:], buf[:n], remote)
			if !valid {
				continue
			}
			s.requestsTotal.Add(1)
			if _, writeErr := udpConn.WriteToUDPAddrPort(respBuf[:rn], remote); writeErr != nil && ctx.Err() == nil {
				s.logger.Debug("stun write error", "error", writeErr)
			}
		}
	}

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
		rn, valid := WriteBindingResponse(respBuf[:], buf[:n], udpAddr)
		if !valid {
			continue
		}
		s.requestsTotal.Add(1)
		if _, writeErr := pc.WriteTo(respBuf[:rn], remoteAddr); writeErr != nil && ctx.Err() == nil {
			s.logger.Debug("stun write error", "error", writeErr)
		}
	}
}

func writeBindingResponseAddrPort(dst []byte, req []byte, sender netip.AddrPort) (int, bool) {
	if !sender.IsValid() || len(req) < stunHeaderSize || len(dst) < stunHeaderSize+24 {
		return 0, false
	}
	msgType := binary.BigEndian.Uint16(req[0:2])
	msgLen := int(binary.BigEndian.Uint16(req[2:4]))
	cookie := binary.BigEndian.Uint32(req[4:8])
	if msgType != stunMsgBindingReq || cookie != stunMagicCookie || msgLen%4 != 0 {
		return 0, false
	}
	if stunHeaderSize+msgLen > len(req) {
		return 0, false
	}

	txID := req[8:20]
	xPort := sender.Port() ^ uint16(stunMagicCookie>>16)
	addr := sender.Addr().Unmap()

	var attrLen int
	if addr.Is4() {
		ip4 := addr.As4()
		attrLen = 12 // 4-byte attr header + 8-byte IPv4 body
		binary.BigEndian.PutUint16(dst[stunHeaderSize:stunHeaderSize+2], stunAttrXorMappedAddr)
		binary.BigEndian.PutUint16(dst[stunHeaderSize+2:stunHeaderSize+4], 8)
		dst[stunHeaderSize+4] = 0
		dst[stunHeaderSize+5] = stunFamilyIPv4
		binary.BigEndian.PutUint16(dst[stunHeaderSize+6:stunHeaderSize+8], xPort)
		var cookieBytes [4]byte
		binary.BigEndian.PutUint32(cookieBytes[:], stunMagicCookie)
		for i := 0; i < 4; i++ {
			dst[stunHeaderSize+8+i] = ip4[i] ^ cookieBytes[i]
		}
	} else if addr.Is6() {
		ip6 := addr.As16()
		attrLen = 24 // 4-byte attr header + 20-byte IPv6 body
		binary.BigEndian.PutUint16(dst[stunHeaderSize:stunHeaderSize+2], stunAttrXorMappedAddr)
		binary.BigEndian.PutUint16(dst[stunHeaderSize+2:stunHeaderSize+4], 20)
		dst[stunHeaderSize+4] = 0
		dst[stunHeaderSize+5] = stunFamilyIPv6
		binary.BigEndian.PutUint16(dst[stunHeaderSize+6:stunHeaderSize+8], xPort)
		var mask [16]byte
		copy(mask[0:4], req[4:8]) // magic cookie
		copy(mask[4:16], txID)
		for i := 0; i < 16; i++ {
			dst[stunHeaderSize+8+i] = ip6[i] ^ mask[i]
		}
	} else {
		return 0, false
	}

	binary.BigEndian.PutUint16(dst[0:2], stunMsgBindingResp)
	binary.BigEndian.PutUint16(dst[2:4], uint16(attrLen))
	binary.BigEndian.PutUint32(dst[4:8], stunMagicCookie)
	copy(dst[8:20], txID)
	return stunHeaderSize + attrLen, true
}

// WriteBindingResponse writes an RFC 5389 STUN Binding Success Response into dst (must be >= 44 bytes).
func WriteBindingResponse(dst []byte, req []byte, sender *net.UDPAddr) (int, bool) {
	if sender == nil {
		return 0, false
	}
	addr, ok := netip.AddrFromSlice(sender.IP)
	if !ok {
		return 0, false
	}
	return writeBindingResponseAddrPort(dst, req, netip.AddrPortFrom(addr, uint16(sender.Port)))
}

// BuildBindingResponse parses an RFC 5389 STUN Binding Request and builds a Binding Success Response
// containing an XOR-MAPPED-ADDRESS attribute for the sender's observed IPv4 or IPv6 endpoint.
func BuildBindingResponse(req []byte, sender *net.UDPAddr) ([]byte, bool) {
	var buf [stunHeaderSize + 24]byte
	n, ok := WriteBindingResponse(buf[:], req, sender)
	if !ok {
		return nil, false
	}
	out := make([]byte, n)
	copy(out, buf[:n])
	return out, true
}
