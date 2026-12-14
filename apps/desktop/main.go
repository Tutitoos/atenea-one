// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0

// Atenea One: aplicación de escritorio (ADR-019, Wails v3). Vive en la bandeja del sistema; la ventana muestra el
// estado de las redes y pide la autorización del sistema para cambiarlas. No tiene privilegios: ejecuta el CLI.
package main

import (
	"embed"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"sync/atomic"
	"time"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/events"

	"github.com/Tutitoos/atenea-one/apps/desktop/internal/app"
	"github.com/Tutitoos/atenea-one/apps/desktop/internal/buildinfo"
	"github.com/Tutitoos/atenea-one/apps/desktop/internal/notify"
	"github.com/Tutitoos/atenea-one/apps/desktop/internal/runtimefilter"
	"github.com/Tutitoos/atenea-one/apps/desktop/internal/secure"
	"github.com/Tutitoos/atenea-one/apps/desktop/internal/traymenu"
	"github.com/Tutitoos/atenea-one/apps/desktop/internal/winstate"
)

// La interfaz se compila antes (`pnpm run build`) y se embebe en el binario: no hay servidor ni puerto.
//
//go:embed all:build/client
var assets embed.FS

//go:embed icons/tray.png
var trayPNG []byte

func main() {
	// ADR-025: el agente del equipo ejecuta `atenea-one-desktop --version` desde una ruta fija. Se atiende antes de crear
	// la aplicación, la ventana, la bandeja o cualquier servicio, y no necesita pantalla.
	if buildinfo.Handle(os.Args[1:], os.Stdout) {
		return
	}
	ui, err := fs.Sub(assets, "build/client")
	if err != nil {
		panic(err)
	}
	core := app.New()
	service := &AteneaService{core: core}
	wails := application.New(application.Options{
		Name:        "Atenea One",
		Description: "Estado y gestión de las redes de Atenea One",
		Services:    []application.Service{application.NewService(service)},
		Assets: application.AssetOptions{
			Handler:    application.AssetFileServerFS(ui),
			Middleware: secure.Middleware(runtimefilter.New()),
		},
		// Aplicación de bandeja: sin icono en el Dock.
		Mac: application.MacOptions{ActivationPolicy: application.ActivationPolicyAccessory},
	})

	smoke := os.Getenv("ATENEA_ONE_SMOKE") == "1"
	// Primera ejecución del usuario (ADR-021): se abre la ventana una vez; en macOS, sin Dock, sería lo único que
	// delata que la aplicación arrancó. El humo no toca la carpeta de configuración real.
	first := !smoke && core.ClaimFirstRun()
	// ADR-042: el ejecutable cambió de nombre; la entrada de inicio de sesión, si existe, pasa a apuntar al nuevo.
	if !smoke {
		if err := core.AutostartRefresh(); err != nil {
			core.Log("no se pudo actualizar el inicio con la sesión: " + err.Error())
		}
	}
	// Tamaño recordado (solo el tamaño, no la posición). El humo no lee ni escribe la carpeta de configuración real.
	var saved winstate.Size
	haveSaved := false
	statePath := ""
	if !smoke {
		if dir, err := core.ConfigDir(); err == nil {
			statePath = filepath.Join(dir, winstate.File)
			saved, haveSaved = winstate.Load(statePath)
		}
	}
	// Las opciones de creación fijan el tamaño del CONTENIDO (en macOS, sin la barra de título), mientras que `Size()`
	// y `SetSize()` hablan del MARCO. Por eso el tamaño guardado no puede ir a las opciones: la ventana crecería lo que
	// mide la barra de título en cada reinicio. Se crea con el tamaño por defecto y el guardado se aplica con
	// `SetSize` cuando la aplicación ya arrancó (antes de eso no hay ventana nativa y solo cambiaría las opciones).
	window := wails.Window.NewWithOptions(application.WebviewWindowOptions{
		Name:      "main",
		Title:     "Atenea One",
		Width:     920,
		Height:    600,
		MinWidth:  winstate.MinWidth,
		MinHeight: winstate.MinHeight,
		URL:       "/",
		Hidden:    !smoke && !first && !slices.Contains(os.Args[1:], "--open"),
	})
	if haveSaved {
		wails.Event.OnApplicationEvent(events.Common.ApplicationStarted, func(*application.ApplicationEvent) {
			window.SetSize(saved.Width, saved.Height)
		})
	}
	saveSize := func() {
		if statePath == "" {
			return
		}
		w, h := window.Size()
		if err := winstate.Save(statePath, winstate.Size{Width: w, Height: h}); err != nil {
			core.Log("tamaño de ventana: " + err.Error())
		}
	}
	// Tras redimensionar se guarda con un debounce corto: el evento llega muchas veces por arrastre.
	var resizeMu sync.Mutex
	var resizeTimer *time.Timer
	window.OnWindowEvent(events.Common.WindowDidResize, func(*application.WindowEvent) {
		resizeMu.Lock()
		defer resizeMu.Unlock()
		if resizeTimer != nil {
			resizeTimer.Stop()
		}
		resizeTimer = time.AfterFunc(800*time.Millisecond, saveSize)
	})
	// Cerrar la ventana la oculta; la aplicación sigue en la bandeja hasta «Salir».
	var quitting atomic.Bool
	window.RegisterHook(events.Common.WindowClosing, func(event *application.WindowEvent) {
		if !quitting.Load() {
			saveSize()
			window.Hide()
			event.Cancel()
		}
	})
	show := func() {
		window.Show()
		window.Focus()
	}
	quit := func() {
		saveSize()
		quitting.Store(true)
		wails.Quit()
	}
	notify.OnClick(show)
	handler := &traymenu.Handler{Show: show, Quit: quit}
	startTray(wails, core, handler, trayPNG)

	if smoke {
		// Prueba de humo: la interfaz embebida carga bajo la CSP y el filtro y llama a métodos vinculados. Sin redes ni
		// cliente (el humo apunta ATENEA_ONE_CLI a una ruta inexistente) la pantalla de inicio abre el asistente (ADR-021),
		// así que debe llegar a NetworkList y también a ClientStatus: comprueba el método nuevo de punta a punta.
		var mu sync.Mutex
		seen := map[string]bool{}
		done := false
		service.onCall = func(method string) {
			fmt.Println("SMOKE-CALL", method)
			mu.Lock()
			defer mu.Unlock()
			seen[method] = true
			if !done && seen["NetworkList"] && seen["ClientStatus"] {
				done = true
				fmt.Println("SMOKE-OK")
				time.AfterFunc(500*time.Millisecond, quit)
			}
		}
		time.AfterFunc(60*time.Second, func() {
			fmt.Println("SMOKE-TIMEOUT")
			quit()
		})
	}
	if err := wails.Run(); err != nil {
		fmt.Fprintln(os.Stderr, "error al ejecutar Atenea One:", err)
		os.Exit(1)
	}
}
