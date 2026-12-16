package stunserver

import (
	"context"
	"encoding/binary"
	"net"
	"testing"
	"time"
)

func buildTestBindingReq(txID [12]byte) []byte {
	req := make([]byte, stunHeaderSize)
	binary.BigEndian.PutUint16(req[0:2], stunMsgBindingReq)
	binary.BigEndian.PutUint16(req[2:4], 0)
	binary.BigEndian.PutUint32(req[4:8], stunMagicCookie)
	copy(req[8:20], txID[:])
	return req
}

func parseXorMappedAddr(t *testing.T, resp []byte, txID [12]byte) (net.IP, int) {
	t.Helper()
	if len(resp) < stunHeaderSize+12 {
		t.Fatalf("short stun response: %d", len(resp))
	}
	if binary.BigEndian.Uint16(resp[0:2]) != stunMsgBindingResp {
		t.Fatalf("unexpected msg type: 0x%x", binary.BigEndian.Uint16(resp[0:2]))
	}
	if binary.BigEndian.Uint32(resp[4:8]) != stunMagicCookie {
		t.Fatalf("unexpected magic cookie")
	}
	for i := 0; i < 12; i++ {
		if resp[8+i] != txID[i] {
			t.Fatalf("txID mismatch at %d", i)
		}
	}
	if binary.BigEndian.Uint16(resp[20:22]) != stunAttrXorMappedAddr {
		t.Fatalf("expected XOR-MAPPED-ADDRESS")
	}
	family := resp[25]
	xPort := binary.BigEndian.Uint16(resp[26:28])
	port := int(xPort ^ uint16(stunMagicCookie>>16))
	switch family {
	case stunFamilyIPv4:
		var cookie [4]byte
		binary.BigEndian.PutUint32(cookie[:], stunMagicCookie)
		ip := make(net.IP, 4)
		for i := 0; i < 4; i++ {
			ip[i] = resp[28+i] ^ cookie[i]
		}
		return ip, port
	case stunFamilyIPv6:
		var mask [16]byte
		binary.BigEndian.PutUint32(mask[0:4], stunMagicCookie)
		copy(mask[4:16], txID[:])
		ip := make(net.IP, 16)
		for i := 0; i < 16; i++ {
			ip[i] = resp[28+i] ^ mask[i]
		}
		return ip, port
	default:
		t.Fatalf("unknown address family: %d", family)
		return nil, 0
	}
}

func TestBuildBindingResponseRejectsMalformed(t *testing.T) {
	sender := &net.UDPAddr{IP: net.ParseIP("198.51.100.10"), Port: 54321}
	if _, ok := BuildBindingResponse([]byte("short"), sender); ok {
		t.Fatal("expected short packet to be rejected")
	}
	badCookie := buildTestBindingReq([12]byte{1, 2, 3})
	badCookie[4] = 0x00
	if _, ok := BuildBindingResponse(badCookie, sender); ok {
		t.Fatal("expected invalid cookie packet to be rejected")
	}
}

func TestStunServerRoundTripIPv4AndIPv6(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	// IPv4 loopback round-trip
	pc4, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("listen udp4: %v", err)
	}
	srv4 := New(pc4.LocalAddr().String(), nil)
	go func() {
		_ = srv4.ServePacketConn(ctx, pc4)
	}()

	cli4, err := net.DialUDP("udp4", nil, pc4.LocalAddr().(*net.UDPAddr))
	if err != nil {
		t.Fatalf("dial udp4: %v", err)
	}
	defer cli4.Close()
	_ = cli4.SetDeadline(time.Now().Add(2 * time.Second))

	tx4 := [12]byte{1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12}
	if _, err := cli4.Write(buildTestBindingReq(tx4)); err != nil {
		t.Fatalf("write udp4: %v", err)
	}
	buf := make([]byte, 256)
	n, err := cli4.Read(buf)
	if err != nil {
		t.Fatalf("read udp4: %v", err)
	}
	ip, port := parseXorMappedAddr(t, buf[:n], tx4)
	expectedPort := cli4.LocalAddr().(*net.UDPAddr).Port
	if !ip.Equal(net.ParseIP("127.0.0.1")) || port != expectedPort {
		t.Fatalf("IPv4 mismatch: got %s:%d, want 127.0.0.1:%d", ip, port, expectedPort)
	}

	// IPv6 loopback round-trip (skip if IPv6 loopback disabled on host)
	pc6, err := net.ListenPacket("udp6", "[::1]:0")
	if err != nil {
		t.Skipf("IPv6 UDP unavailable on host: %v", err)
		return
	}
	srv6 := New(pc6.LocalAddr().String(), nil)
	go func() {
		_ = srv6.ServePacketConn(ctx, pc6)
	}()

	cli6, err := net.DialUDP("udp6", nil, pc6.LocalAddr().(*net.UDPAddr))
	if err != nil {
		t.Skipf("IPv6 dial unavailable: %v", err)
		return
	}
	defer cli6.Close()
	_ = cli6.SetDeadline(time.Now().Add(2 * time.Second))

	tx6 := [12]byte{12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1}
	if _, err := cli6.Write(buildTestBindingReq(tx6)); err != nil {
		t.Fatalf("write udp6: %v", err)
	}
	n6, err := cli6.Read(buf)
	if err != nil {
		t.Fatalf("read udp6: %v", err)
	}
	ip6, port6 := parseXorMappedAddr(t, buf[:n6], tx6)
	expectedPort6 := cli6.LocalAddr().(*net.UDPAddr).Port
	if !ip6.Equal(net.ParseIP("::1")) || port6 != expectedPort6 {
		t.Fatalf("IPv6 mismatch: got [%s]:%d, want [::1]:%d", ip6, port6, expectedPort6)
	}
}
