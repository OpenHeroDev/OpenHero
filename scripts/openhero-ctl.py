#!/usr/bin/env python3
"""CLI helper for driving an OpenHero client over its Unix control socket.

Start OpenHero with:
    OPENHERO_CONTROL_SOCKET=/tmp/openhero.sock ./target-box/release/openhero

Then issue commands:
    scripts/openhero-ctl.py state
    scripts/openhero-ctl.py walk-to 12.5 -4.0 --sprint
    scripts/openhero-ctl.py press interact
    scripts/openhero-ctl.py talk-choose 1
    scripts/openhero-ctl.py screenshot /tmp/shot.png
    scripts/openhero-ctl.py pad-press a
    scripts/openhero-ctl.py pad-press start --hold-ms 500
    scripts/openhero-ctl.py pad-stick right 0 -1 --hold-ms 300
    scripts/openhero-ctl.py menu-focus

The pad commands use a made-up gamepad, so no real one has to be connected.
Buttons have their Xbox names: a, b, x, y, lb, rb, lt, rt, select, start, ls, rs,
up, down, left and right.
"""

import argparse
import json
import os
import socket
import sys


def send_command(sock_path: str, payload: dict, timeout: float = 35.0) -> dict:
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(timeout)
        s.connect(sock_path)
        s.sendall((json.dumps(payload) + "\n").encode("utf-8"))
        buf = bytearray()
        while True:
            chunk = s.recv(65536)
            if not chunk:
                break
            buf.extend(chunk)
            if b"\n" in chunk:
                break
    line = bytes(buf).splitlines()[0].decode("utf-8") if buf else "{}"
    return json.loads(line)


def main() -> int:
    parser = argparse.ArgumentParser(description="Control a running OpenHero viewer.")
    parser.add_argument(
        "--socket",
        default=os.environ.get("OPENHERO_CONTROL_SOCKET", "/tmp/openhero.sock"),
        help="Path to the OpenHero control Unix socket.",
    )
    sub = parser.add_subparsers(dest="cmd", required=True)

    sub.add_parser("ping")
    sub.add_parser("state")
    sub.add_parser("talk-skip")
    sub.add_parser("talk-close")
    sub.add_parser("quit")

    p_move = sub.add_parser("move")
    p_move.add_argument("x", type=float)
    p_move.add_argument("y", type=float)
    p_move.add_argument("--ms", type=int, default=500, dest="duration_ms")
    p_move.add_argument("--sprint", action="store_true", default=None)
    p_move.add_argument("--walk", action="store_true", default=None)
    p_move.add_argument("--no-wait", action="store_true")

    p_walk = sub.add_parser("walk-to")
    p_walk.add_argument("x", type=float, nargs="?")
    p_walk.add_argument("z", type=float, nargs="?")
    p_walk.add_argument("--y", type=float, default=None)
    p_walk.add_argument("--npc", type=str, default=None)
    p_walk.add_argument("--direct", action="store_true")
    p_walk.add_argument("--tolerance", type=float, default=1.8)
    p_walk.add_argument("--timeout-ms", type=int, default=15000)
    p_walk.add_argument("--sprint", action="store_true", default=None)
    p_walk.add_argument("--walk", action="store_true", default=None)

    p_look = sub.add_parser("look")
    p_look.add_argument("--yaw", type=float)
    p_look.add_argument("--pitch", type=float)
    p_look.add_argument("--delta-yaw", type=float)
    p_look.add_argument("--delta-pitch", type=float)

    p_press = sub.add_parser("press")
    p_press.add_argument("action")
    p_press.add_argument("--slot", type=int)

    p_choose = sub.add_parser("talk-choose")
    p_choose.add_argument("choice", type=int)

    p_wait = sub.add_parser("wait")
    p_wait.add_argument("until")
    p_wait.add_argument("--timeout-ms", type=int, default=10000)

    p_shot = sub.add_parser("screenshot")
    p_shot.add_argument("path")

    p_lamps = sub.add_parser(
        "lamp-snapshot", help="write the lit lamps and their shadows to a folder"
    )
    p_lamps.add_argument("folder")

    p_spawn = sub.add_parser("spawn-enemy")
    p_spawn.add_argument("query", nargs="?", default="")

    sub.add_parser("fx-state")
    sub.add_parser("reset-cooldowns")

    p_class = sub.add_parser("set-class")
    p_class.add_argument("class_name")
    p_class.add_argument("--discipline", default=None)

    sub.add_parser("ui-state")

    p_inspect = sub.add_parser("ui-inspect")
    p_inspect.add_argument("filter", nargs="?", default=None)

    p_click = sub.add_parser("ui-click")
    p_click.add_argument("--x", type=float, default=None)
    p_click.add_argument("--y", type=float, default=None)
    p_click.add_argument("--name", type=str, default=None)
    p_click.add_argument("--right", action="store_true")

    p_hover = sub.add_parser("ui-hover")
    p_hover.add_argument("--x", type=float, default=None)
    p_hover.add_argument("--y", type=float, default=None)
    p_hover.add_argument("--name", type=str, default=None)

    p_drag = sub.add_parser("ui-drag")
    p_drag.add_argument("from_x", type=float)
    p_drag.add_argument("from_y", type=float)
    p_drag.add_argument("to_x", type=float)
    p_drag.add_argument("to_y", type=float)
    p_drag.add_argument("--steps", type=int, default=8)

    p_panel = sub.add_parser("ui-panel")
    p_panel.add_argument("panel")
    p_panel.add_argument("--close", action="store_true")

    p_menu = sub.add_parser("ui-menu")
    p_menu.add_argument("action", nargs="?", default="toggle")

    p_pad = sub.add_parser("pad-press", help="press a gamepad button and let it go")
    p_pad.add_argument("button")
    p_pad.add_argument("--hold-ms", type=int, default=0)

    p_pad_down = sub.add_parser("pad-down", help="press a gamepad button and keep it down")
    p_pad_down.add_argument("button")

    p_pad_up = sub.add_parser("pad-up", help="let a gamepad button go")
    p_pad_up.add_argument("button")

    p_stick = sub.add_parser("pad-stick", help="tilt a stick, where y is positive for up")
    p_stick.add_argument("stick", choices=["left", "right"])
    p_stick.add_argument("x", type=float)
    p_stick.add_argument("y", type=float)
    p_stick.add_argument(
        "--hold-ms",
        type=int,
        default=None,
        help="centre the stick after this time; without it the stick stays tilted",
    )

    sub.add_parser("menu-focus", help="show which window and button the gamepad is on")

    p_raw = sub.add_parser("raw")
    p_raw.add_argument("json_str")

    args = parser.parse_args()
    if args.cmd == "raw":
        payload = json.loads(args.json_str)
    elif args.cmd == "move":
        payload = {
            "cmd": "move",
            "x": args.x,
            "y": args.y,
            "duration_ms": args.duration_ms,
            "wait": not args.no_wait,
        }
        if args.sprint is not None:
            payload["sprint"] = args.sprint
        if args.walk is not None:
            payload["walk"] = args.walk
    elif args.cmd == "walk-to":
        payload = {
            "cmd": "walk_to",
            "tolerance": args.tolerance,
            "timeout_ms": args.timeout_ms,
            "direct": args.direct,
        }
        if args.npc is not None:
            payload["npc"] = args.npc
        else:
            payload["x"] = args.x
            payload["z"] = args.z
            if args.y is not None:
                payload["y"] = args.y
        if args.sprint is not None:
            payload["sprint"] = args.sprint
        if args.walk is not None:
            payload["walk"] = args.walk
    elif args.cmd == "look":
        payload = {"cmd": "look"}
        if args.yaw is not None:
            payload["yaw"] = args.yaw
        if args.pitch is not None:
            payload["pitch"] = args.pitch
        if args.delta_yaw is not None:
            payload["delta_yaw"] = args.delta_yaw
        if args.delta_pitch is not None:
            payload["delta_pitch"] = args.delta_pitch
    elif args.cmd == "press":
        payload = {"cmd": "press", "action": args.action}
        if args.slot is not None:
            payload["slot"] = args.slot
    elif args.cmd == "talk-choose":
        payload = {"cmd": "talk_choose", "choice": args.choice}
    elif args.cmd == "talk-skip":
        payload = {"cmd": "talk_skip"}
    elif args.cmd == "talk-close":
        payload = {"cmd": "talk_close"}
    elif args.cmd == "wait":
        payload = {"cmd": "wait", "until": args.until, "timeout_ms": args.timeout_ms}
    elif args.cmd == "screenshot":
        payload = {"cmd": "screenshot", "path": args.path}
    elif args.cmd == "lamp-snapshot":
        # The game may run in another folder.
        payload = {"cmd": "lamp_snapshot", "folder": os.path.abspath(args.folder)}
    elif args.cmd == "spawn-enemy":
        payload = {"cmd": "spawn_enemy", "query": args.query}
    elif args.cmd == "fx-state":
        payload = {"cmd": "fx_state"}
    elif args.cmd == "reset-cooldowns":
        payload = {"cmd": "reset_cooldowns"}
    elif args.cmd == "set-class":
        payload = {"cmd": "set_class", "class": args.class_name}
        if args.discipline is not None:
            payload["discipline"] = args.discipline
    elif args.cmd == "ui-state":
        payload = {"cmd": "ui_state"}
    elif args.cmd == "ui-inspect":
        payload = {"cmd": "ui_inspect"}
        if args.filter is not None:
            payload["filter"] = args.filter
    elif args.cmd == "ui-click":
        payload = {"cmd": "ui_click", "right": args.right}
        if args.name is not None:
            payload["name"] = args.name
        if args.x is not None:
            payload["x"] = args.x
        if args.y is not None:
            payload["y"] = args.y
    elif args.cmd == "ui-hover":
        payload = {"cmd": "ui_hover"}
        if args.name is not None:
            payload["name"] = args.name
        if args.x is not None:
            payload["x"] = args.x
        if args.y is not None:
            payload["y"] = args.y
    elif args.cmd == "ui-drag":
        payload = {
            "cmd": "ui_drag",
            "from_x": args.from_x,
            "from_y": args.from_y,
            "to_x": args.to_x,
            "to_y": args.to_y,
            "steps": args.steps,
        }
    elif args.cmd == "ui-panel":
        payload = {"cmd": "ui_panel", "panel": args.panel, "open": not args.close}
    elif args.cmd == "ui-menu":
        payload = {"cmd": "ui_menu", "action": args.action}
    elif args.cmd == "pad-press":
        payload = {"cmd": "pad_press", "button": args.button, "hold_ms": args.hold_ms}
    elif args.cmd == "pad-down":
        payload = {"cmd": "pad_down", "button": args.button}
    elif args.cmd == "pad-up":
        payload = {"cmd": "pad_up", "button": args.button}
    elif args.cmd == "pad-stick":
        payload = {"cmd": "pad_stick", "stick": args.stick, "x": args.x, "y": args.y}
        if args.hold_ms is not None:
            payload["hold_ms"] = args.hold_ms
    elif args.cmd == "menu-focus":
        payload = {"cmd": "menu_focus"}
    else:
        payload = {"cmd": args.cmd}

    resp = send_command(args.socket, payload)
    print(json.dumps(resp, indent=2))
    return 0 if resp.get("ok") else 1


if __name__ == "__main__":
    sys.exit(main())
