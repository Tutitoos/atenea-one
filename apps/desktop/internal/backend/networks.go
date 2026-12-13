// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0

package backend

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"
)

// envVar devuelve ATENEA_ONE_<sufijo> o, si falta, ATENEA_<sufijo> con un aviso por la salida de error (ADR-042).
// shortcut: la lectura de ATENEA_<sufijo> se borra en la versión de retirada (renombrar-a-atenea-one, fase 11).
func envVar(suffix string) string {
	if p := os.Getenv("ATENEA_ONE_" + suffix); p != "" {
		return p
	}
	p := os.Getenv("ATENEA_" + suffix)
	if p != "" {
		fmt.Fprintf(os.Stderr, "aviso: ATENEA_%s está obsoleta y se retirará: usa ATENEA_ONE_%s\n", suffix, suffix)
	}
	return p
}

// CLIPath es el binario del CLI que instala el paquete. ATENEA_ONE_CLI lo sustituye (desarrollo y pruebas), pero una
// operación con privilegios solo lo ejecuta si pasa CheckCLI.
func CLIPath() string {
	if p := envVar("CLI"); p != "" {
		return p
	}
	switch runtime.GOOS {
	case "darwin":
		return "/Library/Atenea One/bin/atenea-one"
	case "windows":
		return windowsCLIPath()
	}
	return "/usr/bin/atenea-one"
}

// RunDir es el directorio de ejecución de los agentes: ATENEA_ONE_RUN_DIR o el del sistema.
func RunDir() string {
	if p := envVar("RUN_DIR"); p != "" {
		return p
	}
	if runtime.GOOS == "darwin" {
		return "/var/run/atenea-one"
	}
	return "/run/atenea-one"
}

// ClientInfo es lo único que la interfaz sabe del cliente instalado (ADR-021): el sistema, si la aplicación puede
// VER redes en él (Supported), si además puede unir y gestionarlas (CanJoin) y si el cliente está. Sin rutas,
// versiones ni texto del sistema.
type ClientInfo struct {
	OS        string `json:"os"`
	Supported bool   `json:"supported"`
	CanJoin   bool   `json:"can_join"`
	Installed bool   `json:"installed"`
}

// Client comprueba si el CLI está en su ruta fija.
func Client() ClientInfo { return clientFor(runtime.GOOS, CLIPath()) }

func clientFor(goos, cli string) ClientInfo {
	unix := goos == "darwin" || goos == "linux"
	windows := goos == "windows"
	info := ClientInfo{OS: goos, Supported: unix || windows, CanJoin: unix || windows}
	st, err := os.Stat(cli)
	switch {
	case unix:
		info.Installed = err == nil && st.Mode().IsRegular() && st.Mode().Perm()&0o111 != 0
	case windows:
		// Windows no tiene bits de ejecución: basta un fichero normal en la ruta fija.
		info.Installed = err == nil && st.Mode().IsRegular()
	}
	return info
}

// NetworkSocket es el socket de estado de una red unida: <run>/<id8>/status.sock, el mismo que usa el CLI.
func NetworkSocket(id string) (string, error) {
	if !ValidUUID(id) {
		return "", errors.New("identificador de red no válido")
	}
	if runtime.GOOS == "windows" {
		return `\\.\pipe\atenea-one-` + ShortID(id) + `-status`, nil
	}
	return filepath.Join(RunDir(), ShortID(id), "status.sock"), nil
}

// List devuelve `atenea-one network list --json` (sin privilegios), también en Windows. Sin CLI es una lista vacía.
// Rechaza cualquier salida que no sea un array JSON antes de entregarla.
func List() (string, error) {
	cli := CLIPath()
	if _, err := os.Stat(cli); err != nil {
		return "[]", nil
	}
	listCache.mu.Lock()
	if listCache.cli == cli && time.Since(listCache.at) < listTTL {
		text := listCache.text
		listCache.mu.Unlock()
		return text, nil
	}
	gen := listCache.gen
	listCache.mu.Unlock()

	text, err := Run(cli, "network", "list", "--json")
	if err != nil {
		return "", err // los errores no se cachean
	}
	var v any
	if json.Unmarshal([]byte(text), &v) == nil {
		if _, ok := v.([]any); ok {
			listCache.mu.Lock()
			if listCache.gen == gen { // una invalidación durante la lectura descarta este resultado
				listCache.cli, listCache.text, listCache.at = cli, text, time.Now()
			}
			listCache.mu.Unlock()
			return text, nil
		}
	}
	return "", errors.New("`atenea-one network list` devolvió una respuesta inesperada")
}

// listTTL es lo que se reutiliza la última lista: la ventana (5 s), la bandeja y DevicePing/OpenPanel la piden a
// la vez y no necesitan un proceso cada uno.
const listTTL = 3 * time.Second

var listCache struct {
	mu   sync.Mutex
	cli  string
	text string
	at   time.Time
	gen  uint64
}

// InvalidateList descarta la lista guardada: se llama al aplicar un cambio de redes para no mostrar estado viejo.
func InvalidateList() {
	listCache.mu.Lock()
	listCache.at = time.Time{}
	listCache.text = "" // KnownNetwork no debe fiarse de una lista que un cambio acaba de dejar vieja
	listCache.gen++
	listCache.mu.Unlock()
}

// Legacy devuelve `atenea-one network legacy --json`: {"present": bool}. Sin CLI (o en Windows) no hay instalación
// heredada que importar.
func Legacy() (string, error) {
	cli := CLIPath()
	if runtime.GOOS == "windows" {
		return `{"present":false}`, nil
	}
	if _, err := os.Stat(cli); err != nil {
		return `{"present":false}`, nil
	}
	text, err := Run(cli, "network", "legacy", "--json")
	if err != nil {
		return "", err
	}
	var v map[string]any
	if json.Unmarshal([]byte(text), &v) == nil {
		if _, ok := v["present"].(bool); ok {
			return text, nil
		}
	}
	return "", errors.New("`atenea-one network legacy` devolvió una respuesta inesperada")
}

// Inspect decodifica un código sin privilegios, sin disco y sin red (`atenea-one network inspect`).
func Inspect(raw string) (string, error) {
	code, err := NormalizeCode(raw)
	if err != nil {
		return "", err
	}
	text, err := Run(CLIPath(), "network", "inspect", code, "--json")
	if err != nil {
		return "", err
	}
	var v map[string]any
	if json.Unmarshal([]byte(text), &v) == nil && v != nil {
		return text, nil
	}
	return "", errors.New("`atenea-one network inspect` devolvió una respuesta inesperada")
}

// Elevate ejecuta la orden con el diálogo de autorización del sistema. Es una variable para que las pruebas la
// sustituyan: ninguna prueba abre un diálogo real.
var Elevate = func(script, prompt string) (string, error) {
	program, args, err := ElevationCommand(runtime.GOOS, script, prompt)
	if err != nil {
		return "", err
	}
	return RunElevated(program, args...)
}

// CheckCLI comprueba, antes de una operación con privilegios, que ningún usuario sin privilegios puede sustituir el CLI
// (ver trustedPath): vale igual para la ruta fija del paquete que para ATENEA_ONE_CLI. Es una variable para que las pruebas,
// con un CLI falso en un directorio temporal del usuario, la sustituyan.
var CheckCLI = trustedPath

// elevatedCLI es la ruta del CLI para una operación con privilegios, o por qué no se puede confiar en ella.
func elevatedCLI() (string, error) {
	cli := CLIPath()
	if err := CheckCLI(cli); err != nil {
		return "", err
	}
	return cli, nil
}

// safePromptName admite el nombre de la red en el texto del diálogo solo si no puede romper su cita: el texto del diálogo
// no puede contener `"` ni `\` (ElevationCommand los rechaza) y el nombre de un código admite más caracteres (hasta 48
// bytes sin controles ni marcas bidi). Fuera de este alfabeto se usa el texto genérico.
func safePromptName(name string) bool {
	if name == "" || len(name) > 48 || name[0] == ' ' || name[len(name)-1] == ' ' {
		return false
	}
	for i := range len(name) {
		c := name[i]
		if !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '_' || c == ' ' || c == '-') {
			return false
		}
	}
	return true
}

// prompt es el texto del diálogo de autorización. Solo `join` nombra la red (la del código que el usuario acaba de
// confirmar); cambia lo que lee el usuario, no la orden que se ejecuta.
func prompt(op Op, network string) string {
	switch op {
	case OpJoin:
		if safePromptName(network) {
			return "Atenea One quiere unir este equipo a la red «" + network + "»."
		}
		return "Atenea One quiere unir este equipo a una red."
	case OpUp:
		return "Atenea One quiere conectar este equipo a una red."
	case OpDown:
		return "Atenea One quiere desconectar este equipo de una red."
	case OpLeave:
		return "Atenea One quiere sacar este equipo de una red y borrar sus claves."
	}
	return "Atenea One quiere importar la instalación heredada como una red."
}

// Apply ejecuta una operación con el diálogo de autorización del sistema. En `join` el id de la red sale del
// propio código (lo decodifica `inspect`), nunca del llamante: el `up` posterior no puede apuntar a otra red.
func Apply(op, network, code, name string) (string, error) {
	o, err := ParseOp(op)
	if err != nil {
		return "", err
	}
	var joinName string // nombre de la red que dice el código, solo para el texto del diálogo (no entra en la orden)
	var gid uint32
	if o == OpJoin {
		if code == "" {
			return "", errors.New("falta el código")
		}
		text, err := Inspect(code)
		if err != nil {
			return "", err
		}
		var info map[string]any
		if err := json.Unmarshal([]byte(text), &info); err != nil {
			return "", err
		}
		id, _ := info["network_id"].(string)
		if !ValidUUID(id) {
			return "", errors.New("el código no trae un id de red válido")
		}
		network = id
		gid = uint32(os.Getgid())
		joinName, _ = info["name"].(string)
	}
	cli, err := elevatedCLI()
	if err != nil {
		return "", err
	}
	defer InvalidateList() // aunque falle o se cancele, el estado pudo cambiar a medias
	if runtime.GOOS == "windows" {
		return applyWindows(cli, o, network, code, joinName)
	}
	script, err := Script(cli, o, network, code, name, gid)
	if err != nil {
		return "", err
	}
	return Elevate(script, prompt(o, joinName))
}

// applyWindows ejecuta la operación con UAC y recoge su resultado del canal result.json (ADR-017 §8): la salida del
// proceso elevado no se puede capturar. Un fallo trae el mensaje que dejó el CLI; el éxito no necesita más que el estado
// que la interfaz relee con `network list`.
func applyWindows(cli string, o Op, network, code, joinName string) (string, error) {
	nonce, err := newNonce()
	if err != nil {
		return "", err
	}
	script, err := WindowsScript(cli, o, network, code, nonce)
	if err != nil {
		return "", err
	}
	_, runErr := Elevate(script, prompt(o, joinName))
	if runErr != nil && strings.HasPrefix(runErr.Error(), "Cancelado") {
		return "", runErr
	}
	res, readErr := readResult(resultsDir(), nonce)
	switch {
	case readErr == nil && !res.OK:
		return "", errors.New(res.Message)
	case runErr != nil:
		return "", runErr
	case readErr != nil:
		return "", errors.New("la operación terminó sin dejar resultado: comprueba el estado de la red")
	}
	return "", nil
}

// SetServicesPublish activa o apaga la publicación de servicios de ESA red (ADR-024, fase 5) con el diálogo de
// autorización del sistema. Es la única orden elevada con argumentos fijos: `services publish on|off --network <uuid>`.
func SetServicesPublish(network string, on bool) error {
	if runtime.GOOS == "windows" {
		return errors.New("Publicar servicios todavía no está soportado en Windows")
	}
	cli, err := elevatedCLI()
	if err != nil {
		return err
	}
	script, err := ServicesPublishScript(cli, network, on)
	if err != nil {
		return err
	}
	text := "Atenea One quiere dejar de publicar los servicios de este equipo en una red."
	if on {
		text = "Atenea One quiere publicar los servicios de este equipo en una red."
	}
	_, err = Elevate(script, text)
	return err
}

// JoinedNetworks son las redes unidas y su estado persistido, actualizado por el CLI. Un fallo al listarlas es un
// error, no «ninguna red»: quien sondea conserva la última lista buena.
func JoinedNetworks() ([]map[string]any, error) {
	text, err := List()
	if err != nil {
		return nil, err
	}
	var list []any
	if err := json.Unmarshal([]byte(text), &list); err != nil {
		return nil, err
	}
	var out []map[string]any
	for _, item := range list {
		if n, ok := item.(map[string]any); ok {
			if id, _ := n["network_id"].(string); ValidUUID(id) {
				out = append(out, n)
			}
		}
	}
	return out, nil
}

// JoinedNetwork busca una red unida por su id en la lista del CLI (renovada cada listTTL).
func JoinedNetwork(network string) (map[string]any, error) {
	if !ValidUUID(network) {
		return nil, errors.New("identificador de red no válido")
	}
	text, err := List()
	if err != nil {
		return nil, err
	}
	return findNetwork(text, network)
}

// KnownNetwork busca la red en la última lista obtenida aunque haya pasado listTTL. Saber que una red está unida no
// exige sondear otra vez a todos los agentes (lo lento de `atenea-one network list`): unirse o salir desde la aplicación
// invalida la lista, y si el CLI la cambió por fuera el socket del agente falla al leerlo. Sin lista guardada, o sin
// la red en ella, pregunta al CLI como JoinedNetwork.
func KnownNetwork(network string) (map[string]any, error) {
	if !ValidUUID(network) {
		return nil, errors.New("identificador de red no válido")
	}
	listCache.mu.Lock()
	text, cli := listCache.text, listCache.cli
	listCache.mu.Unlock()
	if text != "" && cli == CLIPath() {
		if n, err := findNetwork(text, network); err == nil {
			return n, nil
		}
	}
	return JoinedNetwork(network)
}

func findNetwork(text, network string) (map[string]any, error) {
	var list []any
	if err := json.Unmarshal([]byte(text), &list); err != nil {
		return nil, err
	}
	for _, item := range list {
		if n, ok := item.(map[string]any); ok {
			if id, _ := n["network_id"].(string); id == network {
				return n, nil
			}
		}
	}
	return nil, errors.New("la red no está unida")
}
