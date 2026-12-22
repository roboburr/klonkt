#!/usr/bin/env python3
"""Private dev-updatevoortgang, atomair geschreven en gebaseerd op echte tijden."""

import argparse
import fcntl
import json
import os
import re
import tempfile
import time
from pathlib import Path


PHASES = (
    "checking", "staging", "waiting_build", "building", "trial", "backup",
    "switching", "verifying",
)
TERMINAL = {"ready", "up_to_date", "failed"}
CARGO_TIME = re.compile(r"Finished .* in (?:(\d+)m )?(\d+(?:\.\d+)?)s\s*$", re.M)


def read_json(path):
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
        return value if isinstance(value, dict) else {}
    except (OSError, ValueError):
        return {}


def atomic_json(path, data):
    fd, temp = tempfile.mkstemp(prefix=".progress.", dir=path.parent, text=True)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(data, f, separators=(",", ":"))
            f.write("\n")
        os.replace(temp, path)
    finally:
        if os.path.exists(temp):
            os.unlink(temp)


def seed_duration(path):
    try:
        matches = CARGO_TIME.findall(path.read_text(encoding="utf-8", errors="replace"))
    except OSError:
        return None
    if not matches:
        return None
    minutes, seconds = matches[-1]
    return round(int(minutes or 0) * 60 + float(seconds))


def estimates(status, durations):
    """Voorspel alleen fasen waarvoor een meting bestaat. Wachttijd is onbekend."""
    phase = status["phase"]
    result = {"phaseEstimate": None, "totalEstimate": None}
    if phase not in PHASES:
        status.update(result)
        return
    if phase != "waiting_build" and phase in durations:
        result["phaseEstimate"] = durations[phase]
    remaining = PHASES[PHASES.index(phase):]
    if all(p in durations and p != "waiting_build" for p in remaining):
        result["totalEstimate"] = sum(durations[p] for p in remaining)
    status.update(result)


def main():
    cli = argparse.ArgumentParser()
    cli.add_argument("command", choices=("start", "seed", "target", "phase", "heartbeat"))
    cli.add_argument("value", nargs="?")
    args = cli.parse_args()
    root = Path(os.environ["KLONKT_DEV_UPDATE_DIR"])
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    status_path = root / "status.json"
    history_path = root / "durations.json"
    with (root / "progress.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        now = int(time.time())
        history = read_json(history_path)
        status = read_json(status_path)
        if args.command == "start":
            status = {
                "phase": "checking", "startedAt": now, "phaseStartedAt": now,
                "completed": [], "durations": {}, "target": None,
            }
        elif args.command == "seed":
            if "building" not in history:
                seconds = seed_duration(Path(args.value))
                if seconds is not None:
                    history["building"] = seconds
                    atomic_json(history_path, history)
        elif args.command == "target":
            status["target"] = args.value
        elif args.command == "phase":
            phase = args.value
            if phase not in PHASES and phase not in TERMINAL and phase != "rollback":
                raise ValueError(f"Ongeldige fase: {phase}")
            old = status["phase"]
            if phase not in ("failed", "rollback") and old in PHASES and old != phase:
                status["durations"][old] = max(0, now - status["phaseStartedAt"])
                status["completed"].append(old)
            if phase == "rollback" or (phase == "failed" and "failedPhase" not in status):
                status["failedPhase"] = old
            status["phase"] = phase
            status["phaseStartedAt"] = now
            if phase in TERMINAL:
                status["finishedAt"] = now
                if phase == "ready":
                    # Gebruik uitsluitend werkelijk doorlopen fasen van een succesvolle update.
                    history.update(status["durations"])
                    atomic_json(history_path, history)
        elif args.command == "heartbeat" and status.get("phase") in TERMINAL:
            return
        status["updatedAt"] = now
        estimates(status, history)
        atomic_json(status_path, status)


if __name__ == "__main__":
    main()
