package main

import (
	"fmt"
	"io"
	"os"

	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
)

func main() {
	if len(os.Args) < 2 {
		fmt.Fprintln(os.Stderr, "usage: protointerop <encode-sample|decode-stdin> [sample]")
		os.Exit(2)
	}
	switch os.Args[1] {
	case "encode-sample":
		if len(os.Args) < 3 {
			fmt.Fprintln(os.Stderr, "missing sample name")
			os.Exit(2)
		}
		samples := protocol.CanonicalValidSamples()
		env, ok := samples[os.Args[2]]
		if !ok {
			fmt.Fprintf(os.Stderr, "unknown sample: %s\n", os.Args[2])
			os.Exit(2)
		}
		raw, err := protocol.EncodeEnvelope(env)
		if err != nil {
			fmt.Fprintf(os.Stderr, "encode error: %v\n", err)
			os.Exit(1)
		}
		_, _ = os.Stdout.Write(raw)
	case "decode-stdin":
		raw, err := io.ReadAll(os.Stdin)
		if err != nil {
			fmt.Fprintf(os.Stderr, "stdin read error: %v\n", err)
			os.Exit(1)
		}
		env, err := protocol.DecodeAndValidateEnvelope(raw)
		if err != nil {
			fmt.Fprintf(os.Stderr, "decode error: %v\n", err)
			os.Exit(1)
		}
		fmt.Printf("ok version=%d id=%s\n", env.ProtocolVersion, env.MessageId)
	default:
		fmt.Fprintf(os.Stderr, "unknown command: %s\n", os.Args[1])
		os.Exit(2)
	}
}
