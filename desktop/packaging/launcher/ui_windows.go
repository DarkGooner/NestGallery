package main

import (
	"fmt"
	"runtime"
	"syscall"
	"unsafe"
)

const program = "NestGallery.exe"

var (
	user32      = syscall.NewLazyDLL("user32.dll")
	createWin   = user32.NewProc("CreateWindowExW")
	setText     = user32.NewProc("SetWindowTextW")
	peekMessage = user32.NewProc("PeekMessageW")
	dispatch    = user32.NewProc("DispatchMessageW")
	waitMessage = user32.NewProc("MsgWaitForMultipleObjects")
	destroy     = user32.NewProc("DestroyWindow")
	metrics     = user32.NewProc("GetSystemMetrics")
	messageBox  = user32.NewProc("MessageBoxW")
)

func text(s string) uintptr {
	p, _ := syscall.UTF16PtrFromString(s)
	return uintptr(unsafe.Pointer(p))
}

func fail(msg string) { messageBox.Call(0, text(msg), text("NestGallery"), 0x10) }

type window struct {
	percent chan int
	done    chan struct{}
}

// showProgress shows a small "first start" window from its own thread.
func showProgress() *window {
	w := &window{make(chan int, 64), make(chan struct{})}
	go func() {
		runtime.LockOSThread()
		defer close(w.done)
		const width, height = 420, 90
		sw, _, _ := metrics.Call(0)
		sh, _, _ := metrics.Call(1)
		caption := func(p int) uintptr {
			return text(fmt.Sprintf("\nPreparing NestGallery for its first start…  %d%%", p))
		}
		// WS_POPUP | WS_VISIBLE | WS_BORDER | SS_CENTER, topmost
		h, _, _ := createWin.Call(8, text("STATIC"), caption(0), 0x90800001, (sw-width)/2, (sh-height)/2, width, height, 0, 0, 0, 0)
		last := 0
		for {
			var msg [64]byte
			for {
				got, _, _ := peekMessage.Call(uintptr(unsafe.Pointer(&msg)), 0, 0, 0, 1)
				if got == 0 {
					break
				}
				dispatch.Call(uintptr(unsafe.Pointer(&msg)))
			}
			select {
			case p, ok := <-w.percent:
				if !ok {
					destroy.Call(h)
					return
				}
				if p > last {
					last = p
					setText.Call(h, caption(p))
				}
			default:
				waitMessage.Call(0, 0, 0, 30, 0x4FF)
			}
		}
	}()
	return w
}

func (w *window) set(p int) {
	select {
	case w.percent <- p:
	default:
	}
}
func (w *window) close() { close(w.percent); <-w.done }
