#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
MODE=""
MONITOR_ARGS=()
CAMERA_ARGS=()

usage() {
    cat <<'USAGE'
Uso:
  ./hotplug-test.sh --monitor [opções]
  ./hotplug-test.sh --camera [opções]
  ./hotplug-test.sh --all [opções]

Modos:
  --monitor                     Testa a saída externa pelo KScreen e portal KDE.
  --camera                      Testa remoção/recuperação da câmera USB externa.
  --all                         Executa primeiro o monitor e depois a câmera.

Opções do monitor:
  --connector NOME              Conector KScreen (padrão: HDMI-A-1).
  --source NOME                 Nome exato no seletor do portal.
  --dialog-title TÍTULO         Título do diálogo do portal.
  --monitor-capture-seconds N   Duração da captura (padrão: 60).
  --disconnect-wait-seconds N   Espera após desativar a saída (padrão: 5).

Opções da câmera:
  --camera-serial SERIAL        Serial hexadecimal (padrão: 32EB7C0F).
  --camera-capture-seconds N    Duração da captura (padrão: 45; mínimo: 15).

Após --, opções restantes são encaminhadas ao teste Python do modo escolhido.
Não use argumentos após -- com --all.

Exemplos:
  ./hotplug-test.sh --monitor
  ./hotplug-test.sh --monitor --connector HDMI-A-1 \
    --source 'Samsung Electric Company S22A33x (HDMI-A-1)'
  ./hotplug-test.sh --camera --camera-serial 32EB7C0F
  ./hotplug-test.sh --all
  ./hotplug-test.sh --monitor -- --disconnect-wait-seconds 8
USAGE
}

fail() {
    printf 'Erro: %s\n' "$1" >&2
    printf 'Use ./hotplug-test.sh --help para ver os parâmetros.\n' >&2
    exit 2
}

require_value() {
    local option="$1"
    if (($# < 2)) || [[ -z "$2" || "$2" == --* ]]; then
        fail "a opção $option precisa de um valor"
    fi
}

while (($#)); do
    case "$1" in
        --help|-h)
            usage
            exit 0
            ;;
        --monitor|--camera|--all)
            [[ -z "$MODE" ]] || fail "escolha somente um modo"
            MODE="$1"
            shift
            ;;
        --connector)
            require_value "$1" "${2-}"
            MONITOR_ARGS+=(--connector "$2")
            shift 2
            ;;
        --source)
            require_value "$1" "${2-}"
            MONITOR_ARGS+=(--source "$2")
            shift 2
            ;;
        --dialog-title)
            require_value "$1" "${2-}"
            MONITOR_ARGS+=(--dialog-title "$2")
            shift 2
            ;;
        --monitor-capture-seconds)
            require_value "$1" "${2-}"
            MONITOR_ARGS+=(--capture-seconds "$2")
            shift 2
            ;;
        --disconnect-wait-seconds)
            require_value "$1" "${2-}"
            MONITOR_ARGS+=(--disconnect-wait-seconds "$2")
            shift 2
            ;;
        --camera-serial)
            require_value "$1" "${2-}"
            CAMERA_ARGS+=(--serial "$2")
            shift 2
            ;;
        --camera-capture-seconds)
            require_value "$1" "${2-}"
            CAMERA_ARGS+=(--capture-seconds "$2")
            shift 2
            ;;
        --)
            [[ -n "$MODE" ]] || fail "selecione o modo antes de --"
            shift
            if [[ "$MODE" == --all && $# -gt 0 ]]; then
                fail "argumentos após -- não podem ser divididos entre os dois testes"
            elif [[ "$MODE" == --monitor ]]; then
                MONITOR_ARGS+=("$@")
            elif [[ "$MODE" == --camera ]]; then
                CAMERA_ARGS+=("$@")
            fi
            break
            ;;
        *)
            fail "opção desconhecida: $1"
            ;;
    esac
done

[[ -n "$MODE" ]] || fail "informe --monitor, --camera ou --all"
if [[ "$MODE" == --monitor ]] && ((${#CAMERA_ARGS[@]})); then
    fail "use opções --camera-* somente com --camera ou --all"
fi
if [[ "$MODE" == --camera ]] && ((${#MONITOR_ARGS[@]})); then
    fail "use opções do monitor somente com --monitor ou --all"
fi

run_monitor_test() {
    local python="$ROOT_DIR/artifacts/kwin-mcp/venv/bin/python"
    [[ -x "$python" ]] || {
        printf 'KWin MCP não instalado. Consulte a seção correspondente no README.md.\n' >&2
        return 1
    }
    "$python" "$ROOT_DIR/.codex/test-monitor-output-cycle.py" "${MONITOR_ARGS[@]}"
}

run_camera_test() {
    command -v python3 >/dev/null || {
        printf 'python3 não foi encontrado no PATH.\n' >&2
        return 1
    }
    python3 "$ROOT_DIR/.codex/test-camera-usb-hotplug.py" "${CAMERA_ARGS[@]}"
}

case "$MODE" in
    --monitor)
        run_monitor_test
        ;;
    --camera)
        run_camera_test
        ;;
    --all)
        run_monitor_test
        run_camera_test
        ;;
esac
