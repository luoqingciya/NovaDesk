package wsserver

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/memory"
	"github.com/luoqingciya/NovaDesk/server/internal/application"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

func TestHubCloseAllDrainsPreRegisterAndRejectsNewUpgrades(t *testing.T) {
	store := memory.NewStore()
	svc := application.NewSignalService(store, store, 30*time.Second)
	hub := NewHub(svc, "test", nil)
	srv := httptest.NewServer(hub)
	defer srv.Close()
	wsURL := "ws" + strings.TrimPrefix(srv.URL, "http")

	ws, _, err := websocket.DefaultDialer.Dial(wsURL, nil)
	if err != nil {
		t.Fatalf("dial pre-register: %v", err)
	}
	defer ws.Close()

	time.Sleep(20 * time.Millisecond)
	hub.CloseAll()

	_ = ws.SetReadDeadline(time.Now().Add(time.Second))
	if _, _, readErr := ws.ReadMessage(); readErr == nil {
		t.Fatal("expected pre-register websocket to be closed by CloseAll")
	}

	rec := httptest.NewRecorder()
	req := httptest.NewRequest(http.MethodGet, "/ws/v1", nil)
	hub.ServeHTTP(rec, req)
	if rec.Code != http.StatusServiceUnavailable {
		t.Fatalf("expected 503 after CloseAll, got %d", rec.Code)
	}
}

func TestEndSessionOnceAtomicityUnderConcurrency(t *testing.T) {
	ctx := context.Background()
	store := memory.NewStore()
	svc := application.NewSignalService(store, store, 30*time.Second)

	if err := store.CreateSession(ctx, domain.SessionRecord{
		SessionID: "sess-race-1",
		CallerID:  "ctrl-01",
		CalleeID:  "host-01",
		Status:    domain.StatusActive,
		ExpiresAt: time.Now().Add(time.Minute),
	}); err != nil {
		t.Fatal(err)
	}

	var firstEndCount atomic.Int32
	var wg sync.WaitGroup
	actors := []string{"ctrl-01", "host-01", "ctrl-01", "host-01"}
	for _, actor := range actors {
		wg.Add(1)
		go func(id string) {
			defer wg.Done()
			_, alreadyEnded, err := svc.EndSessionOnce(ctx, "sess-race-1", id)
			if err != nil {
				t.Errorf("unexpected error: %v", err)
				return
			}
			if !alreadyEnded {
				firstEndCount.Add(1)
			}
		}(actor)
	}
	wg.Wait()
	if got := firstEndCount.Load(); got != 1 {
		t.Fatalf("expected exactly 1 caller to observe alreadyEnded=false, got %d", got)
	}
}
