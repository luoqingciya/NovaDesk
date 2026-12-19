package main

import (
	"context"
	"os"
	"os/signal"
	"syscall"
)

func serve(path string) error {
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	run(ctx, path)
	return nil
}
