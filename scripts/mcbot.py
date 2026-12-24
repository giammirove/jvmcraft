#!/usr/bin/env python3
"""Headless offline-mode Minecraft join bot, for testing JVMCraft servers.

Logs in like the vanilla client (login -> configuration -> play), answers
everything the server waits on (keep-alive, ping, teleport confirm, chunk-batch
acks, player_loaded), and reports how long joining took.

"Joined" = the vanilla client leaving the "Joining world" screen: it has the
player position AND the chunk the player stands in.

Packet IDs are for Minecraft 26.4.1 (protocol 779), taken from the server's own
report: java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --reports
(out/reports/packets.json). For another version pass --packets <packets.json>.

Usage:
  scripts/mcbot.py [--host 127.0.0.1] [--port 25565] [--name Bot]
                   [--view-distance 10] [--timeout 180] [--stay 30] [--break N]
--break N: after joining, break N blocks next to the player one at a time
(player_action START_DESTROY; instant in creative mode) and report each
break's latency until the server's block_changed_ack.
--survival (with --break N, server in survival mode): dig like a survival
player instead: START_DESTROY, hold for --dig-ms (default 1000; grass/dirt by
hand take 0.9/0.75 s), STOP_DESTROY. Reports break_ms (STOP_DESTROY -> the
block_update to air) and pickup_ms (STOP_DESTROY -> take_item_entity of the
drop, collected by stepping into the hole). Uses the 8 surface blocks around
the player, so at most 8 digs per session.
--rcon PORT (password in env MCBOT_RCON_PASS; for --survival): before
digging, build a fixed 5x5 test platform at y=200 above the spawn point
(stone floor, dirt layer, air above) and teleport the bot onto it over RCON,
so every run digs the same dirt blocks whatever the spawn terrain is.
Exit code: 0 joined (and stayed connected for --stay seconds), 1 otherwise.
Prints a final machine-readable line:  RESULT joined=1 join_s=12.3 ...
"""
import argparse
import json
import socket
import struct
import sys
import time
import uuid
import zlib

PROTOCOL = 779  # 26.4.1

# (phase, direction) -> {name: id}; only the packets the bot uses.
DEFAULT_IDS = {
    ("login", "clientbound"): {"login_disconnect": 0, "key": 1, "login_finished": 2,
                               "setup_compression": 3, "custom_query": 4,
                               "cookie_request": 5, "apply_options": 6},
    ("login", "serverbound"): {"hello": 0, "custom_query_answer": 2,
                               "login_acknowledged": 3, "cookie_response": 4,
                               "options_applied": 5},
    ("configuration", "clientbound"): {"cookie_request": 0, "disconnect": 2,
                                       "finish_configuration": 3, "keep_alive": 4,
                                       "ping": 5, "select_known_packs": 15,
                                       "code_of_conduct": 20},
    ("configuration", "serverbound"): {"client_information": 0, "cookie_response": 1,
                                       "finish_configuration": 3, "keep_alive": 4,
                                       "pong": 5, "select_known_packs": 7,
                                       "accept_code_of_conduct": 9},
    ("play", "clientbound"): {"chunk_batch_finished": 12, "chunk_batch_start": 13,
                              "disconnect": 33, "keep_alive": 46,
                              "level_chunk_with_light": 47, "login": 51, "ping": 63,
                              "player_position": 74, "start_configuration": 121,
                              "block_changed_ack": 5, "block_update": 9,
                              "take_item_entity": 128},
    ("play", "serverbound"): {"accept_teleportation": 0, "chunk_batch_received": 11,
                              "client_information": 14,
                              "configuration_acknowledged": 16, "keep_alive": 28,
                              "player_loaded": 44, "pong": 45, "player_action": 41,
                              "move_player_pos": 30, "client_tick_end": 13},
}


def load_ids(path):
    if not path:
        return DEFAULT_IDS
    d = json.load(open(path))
    ids = {}
    for (phase, direction), names in DEFAULT_IDS.items():
        table = d[phase][direction]
        ids[(phase, direction)] = {
            n: table[("minecraft:" + n)]["protocol_id"] for n in names
            if ("minecraft:" + n) in table
        }
    return ids


# ---- wire encoding -------------------------------------------------------

def varint(v):
    v &= 0xFFFFFFFF
    out = bytearray()
    while True:
        b = v & 0x7F
        v >>= 7
        if v:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def string(s):
    b = s.encode("utf-8")
    return varint(len(b)) + b


class Buf:
    def __init__(self, data):
        self.d = data
        self.i = 0

    def varint(self):
        v = shift = 0
        while True:
            b = self.d[self.i]
            self.i += 1
            v |= (b & 0x7F) << shift
            if not b & 0x80:
                break
            shift += 7
        if v & 0x80000000:
            v -= 1 << 32
        return v

    def take(self, n):
        b = self.d[self.i:self.i + n]
        self.i += n
        return b

    def long(self):
        return struct.unpack(">q", self.take(8))[0]

    def int(self):
        return struct.unpack(">i", self.take(4))[0]

    def double(self):
        return struct.unpack(">d", self.take(8))[0]

    def string(self):
        return self.take(self.varint()).decode("utf-8", "replace")

    def rest(self):
        return self.d[self.i:]


class Conn:
    def __init__(self, host, port, timeout):
        self.s = socket.create_connection((host, port), timeout=timeout)
        self.s.settimeout(timeout)
        self.threshold = -1      # receive side
        self.out_threshold = -1  # send side
        self.rbuf = bytearray()
        self.debug = False

    def send(self, pid, payload=b""):
        data = varint(pid) + payload
        if self.out_threshold >= 0:
            if len(data) >= self.out_threshold:
                data = varint(len(data)) + zlib.compress(data)
            else:
                data = varint(0) + data
        self.s.sendall(varint(len(data)) + data)

    def _fill(self, n):
        while len(self.rbuf) < n:
            chunk = self.s.recv(65536)
            if not chunk:
                raise ConnectionError("server closed the connection")
            self.rbuf += chunk

    def recv(self):
        # packet length varint
        length = shift = 0
        i = 0
        while True:
            self._fill(i + 1)
            b = self.rbuf[i]
            i += 1
            length |= (b & 0x7F) << shift
            if not b & 0x80:
                break
            shift += 7
        self._fill(i + length)
        data = bytes(self.rbuf[i:i + length])
        del self.rbuf[:i + length]
        if self.debug:
            print("[debug] frame len=%d thr=%d head=%s" % (length, self.threshold, data[:24].hex()), flush=True)
        if self.threshold >= 0:
            b = Buf(data)
            dlen = b.varint()
            data = zlib.decompress(b.rest()) if dlen else b.rest()
        b = Buf(data)
        return b.varint(), b


def rcon(host, port, password, commands):
    """Minimal RCON client (Source RCON protocol, as the vanilla server)."""
    s = socket.create_connection((host, port), timeout=30)

    def pkt(rid, typ, body):
        d = struct.pack("<ii", rid, typ) + body.encode() + b"\x00\x00"
        s.sendall(struct.pack("<i", len(d)) + d)
        n = struct.unpack("<i", recv_exact(4))[0]
        d = recv_exact(n)
        return struct.unpack("<i", d[:4])[0], d[8:-2].decode("utf-8", "replace")

    def recv_exact(n):
        b = b""
        while len(b) < n:
            c = s.recv(n - len(b))
            if not c:
                raise ConnectionError("rcon closed")
            b += c
        return b

    if pkt(1, 3, password)[0] == -1:
        raise ConnectionError("rcon auth failed")
    out = [pkt(2, 2, cmd)[1] for cmd in commands]
    s.close()
    return out


def block_pos(x, y, z):
    """BlockPos.asLong: x:26 | z:26 | y:12 bits."""
    v = ((x & 0x3FFFFFF) << 38) | ((z & 0x3FFFFFF) << 12) | (y & 0xFFF)
    return struct.pack(">q", v - (1 << 64) if v >= 1 << 63 else v)


def text_of(b):
    """Best-effort readable text from a disconnect payload (NBT/JSON component)."""
    raw = b.rest()
    s = "".join(chr(c) if 32 <= c < 127 else " " for c in raw)
    return " ".join(s.split())[:300]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=25565)
    ap.add_argument("--name", default="Bot")
    ap.add_argument("--view-distance", type=int, default=10)
    ap.add_argument("--timeout", type=float, default=180,
                    help="seconds allowed from connect to joined")
    ap.add_argument("--stay", type=float, default=30,
                    help="seconds to stay connected after joining")
    ap.add_argument("--break", dest="breaks", type=int, default=0,
                    help="after joining, break N blocks and time each one")
    ap.add_argument("--survival", action="store_true",
                    help="--break digs survival-style and times the drop pickup")
    ap.add_argument("--dig-ms", type=float, default=1000,
                    help="--survival: how long to hold the dig before STOP_DESTROY")
    ap.add_argument("--dig-timeout", type=float, default=30,
                    help="--survival: seconds to wait for the break, then for the pickup")
    ap.add_argument("--rcon", type=int,
                    help="RCON port: build a fixed dig platform first (MCBOT_RCON_PASS)")
    ap.add_argument("--packets", help="packets.json from the server's --reports")
    ap.add_argument("--quiet", action="store_true")
    ap.add_argument("--debug", action="store_true", help="hex-dump received frames")
    a = ap.parse_args()
    ids = load_ids(a.packets)

    t0 = time.monotonic()
    marks = {}

    def mark(k):
        if k not in marks:
            marks[k] = time.monotonic() - t0
            if not a.quiet:
                print("[%7.2fs] %s" % (marks[k], k), flush=True)

    def result(joined, reason=""):
        fields = {
            "joined": int(joined),
            "join_s": "%.2f" % marks["joined"] if "joined" in marks else "-",
            "play_s": "%.2f" % marks["play_login"] if "play_login" in marks else "-",
            "first_chunk_s": "%.2f" % marks["first_chunk"] if "first_chunk" in marks else "-",
            "chunks": len(chunks),
            "keepalives": keepalives,
        }
        if a.breaks:
            fields["breaks"] = len(break_ms)
            fields["break_ms"] = ",".join("%.0f" % v for v in break_ms) or "-"
            if a.survival:
                fields["pickups"] = sum(1 for v in pickup_ms if v is not None)
                fields["pickup_ms"] = ",".join("-" if v is None else "%.0f" % v
                                               for v in pickup_ms) or "-"
        line = "RESULT " + " ".join("%s=%s" % kv for kv in fields.items())
        if reason:
            line += " reason=" + json.dumps(reason)
        print(line, flush=True)
        sys.exit(0 if joined else 1)

    chunks = set()
    keepalives = 0
    break_ms = []
    pickup_ms = []
    dig = None           # --survival: the dig in progress (dict)
    my_eid = None
    break_plan = []      # block positions still to break
    break_sent = None    # (sequence, send time) of the break in flight
    break_at = None      # when to start breaking (shortly after joining)
    fpos = None
    seq = 0
    await_platform = None

    def move(x, y, z):
        # One client tick: position (on ground), then the tick end that
        # lets the server accept the next position packet.
        c.send(ids[("play", "serverbound")]["move_player_pos"], struct.pack(">ddd", x, y, z) + b"\x01")
        c.send(ids[("play", "serverbound")]["client_tick_end"])

    def plan_survival():
        nonlocal break_plan, break_at
        # Standing on the ground (the server divides an airborne player's dig
        # speed by 5, as for the vanilla client).
        move(*fpos)
        bx, by, bz = int(fpos[0] // 1), int(fpos[1] // 1) - 1, int(fpos[2] // 1)
        ring = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)]
        break_plan = [(bx + dx, by, bz + dz) for dx, dz in ring[:a.breaks]]
        break_at = time.monotonic() + 2.0
    try:
        c = Conn(a.host, a.port, timeout=max(a.timeout, a.stay) + 5)
    except OSError as e:
        print("RESULT joined=0 reason=%s" % json.dumps("connect: %s" % e), flush=True)
        sys.exit(1)
    c.debug = a.debug
    mark("connected")

    # handshake (intent 2 = login) + hello
    c.send(0, varint(PROTOCOL) + string(a.host) + struct.pack(">H", a.port) + varint(2))
    pid_uuid = uuid.uuid3(uuid.NAMESPACE_OID, "OfflinePlayer:" + a.name).bytes
    c.send(ids[("login", "serverbound")]["hello"], string(a.name) + pid_uuid)

    phase = "login"
    pending_threshold = -1
    pos = None
    deadline = t0 + a.timeout
    stay_until = None
    client_info = (string("en_us") + struct.pack(">b", a.view_distance) + varint(0)
                   + b"\x01" + b"\x7f" + varint(1) + b"\x00" + b"\x01" + varint(0))

    try:
        while True:
            now = time.monotonic()
            if stay_until is None and now > deadline:
                result(False, "timed out before joining (phase=%s)" % phase)
            if stay_until is not None and now > stay_until:
                result(True)
            pid, b = c.recv()
            cb = ids[(phase, "clientbound")]
            sb = ids[(phase, "serverbound")]

            if phase == "login":
                # 26.x: setup_compression only announces the threshold; it
                # takes effect after a packet carrying the compression flag
                # (ConnectionOptionsPacket.FLAG_COMPRESSION = 2): the trailing
                # options byte of login_finished, or apply_options (acked by
                # options_applied).
                if pid == cb["setup_compression"]:
                    pending_threshold = b.varint()
                elif pid == cb["login_finished"]:
                    mark("login_finished")
                    opts = b.rest()[-1]
                    if opts & 1:
                        result(False, "server enabled encryption (online mode)")
                    # Server compresses what it sends from here on; it starts
                    # decompressing what it receives after this ack.
                    if opts & 2:
                        c.threshold = pending_threshold
                    c.send(sb["login_acknowledged"])
                    if opts & 2:
                        c.out_threshold = pending_threshold
                    phase = "configuration"
                    c.send(ids[("configuration", "serverbound")]["client_information"],
                           client_info)
                elif pid == cb["apply_options"]:
                    opts = b.take(1)[0]
                    if opts & 2:
                        c.threshold = pending_threshold
                    c.send(sb["options_applied"])
                    if opts & 2:
                        c.out_threshold = pending_threshold
                elif pid == cb["custom_query"]:
                    qid = b.varint()
                    c.send(sb["custom_query_answer"], varint(qid) + b"\x00")
                elif pid == cb["cookie_request"]:
                    c.send(sb["cookie_response"], string(b.string()) + b"\x00")
                elif pid == cb["login_disconnect"]:
                    result(False, "kicked at login: " + text_of(b))
                elif pid == cb["key"]:
                    result(False, "server is in online mode (encryption requested)")

            elif phase == "configuration":
                if pid == cb["keep_alive"]:
                    keepalives += 1
                    c.send(sb["keep_alive"], b.take(8))
                elif pid == cb["ping"]:
                    c.send(sb["pong"], b.take(4))
                elif pid == cb["select_known_packs"]:
                    # Echo the server's packs back: the client "has" vanilla.
                    c.send(sb["select_known_packs"], b.rest())
                elif pid == cb["code_of_conduct"]:
                    c.send(sb["accept_code_of_conduct"])
                elif pid == cb["cookie_request"]:
                    c.send(sb["cookie_response"], string(b.string()) + b"\x00")
                elif pid == cb["finish_configuration"]:
                    mark("configured")
                    c.send(sb["finish_configuration"])
                    phase = "play"
                elif pid == cb["disconnect"]:
                    result(False, "kicked in configuration: " + text_of(b))

            else:  # play
                if pid == cb["keep_alive"]:
                    keepalives += 1
                    c.send(sb["keep_alive"], b.take(8))
                elif pid == cb["ping"]:
                    c.send(sb["pong"], b.take(4))
                elif pid == cb["login"]:
                    my_eid = b.int()
                    mark("play_login")
                elif pid == cb["player_position"]:
                    # id, pos (3 doubles), delta (3 doubles), yRot, xRot, relatives.
                    # 26.x's ack echoes the resulting position and rotation.
                    tid = b.varint()
                    x, y, z = b.double(), b.double(), b.double()
                    b.take(24)
                    yrot, xrot = struct.unpack(">ff", b.take(8))
                    c.send(sb["accept_teleportation"], varint(tid)
                           + struct.pack(">dddff", x, y, z, yrot, xrot))
                    if pos is None:
                        mark("position (%.1f, %.1f, %.1f)" % (x, y, z))
                        marks["position"] = marks.get("position", time.monotonic() - t0)
                    pos = (int(x) >> 4, int(z) >> 4)
                    fpos = (x, y, z)
                    if await_platform is not None and abs(x - await_platform[0]) < 0.01 \
                            and abs(y - await_platform[1]) < 0.01 and abs(z - await_platform[2]) < 0.01:
                        await_platform = None
                        plan_survival()
                elif pid == cb["level_chunk_with_light"]:
                    cx, cz = b.int(), b.int()
                    chunks.add((cx, cz))
                    mark("first_chunk")
                elif pid == cb["block_update"] and dig is not None and dig["state"] == "wait_air":
                    v = b.long()
                    bx_, by_, bz_ = v >> 38, (v << 52 >> 52) & 0xFFF, (v << 26 >> 38) & 0x3FFFFFF
                    by_ = by_ - 4096 if by_ >= 2048 else by_
                    bz_ = bz_ - (1 << 26) if bz_ >= (1 << 25) else bz_
                    bx_ = bx_ - (1 << 26) if bx_ >= (1 << 25) else bx_
                    st_ = b.varint()
                    if a.debug:
                        print("block_update", (bx_, by_, bz_), st_, "dig", dig["pos"], flush=True)
                    if (bx_, by_, bz_) == dig["pos"] and st_ == 0:  # air
                        now = time.monotonic()
                        dig["break_ms"] = (now - dig["t_stop"]) * 1000
                        break_ms.append(dig["break_ms"])
                        # Step into the hole: the drop lands there.
                        hx, hy, hz = dig["pos"]
                        # Over the hole, then down (the server resolves Y first).
                        move(hx + 0.5, fpos[1], hz + 0.5)
                        move(hx + 0.5, hy, hz + 0.5)
                        dig["state"] = "wait_pickup"
                        dig["deadline"] = now + a.dig_timeout
                        if not a.quiet:
                            print("[%7.2fs] dig %s broken %.0f ms after STOP_DESTROY"
                                  % (now - t0, dig["pos"], dig["break_ms"]), flush=True)
                elif pid == cb["take_item_entity"] and dig is not None and dig["state"] == "wait_pickup":
                    b.varint()
                    if b.varint() == my_eid:
                        now = time.monotonic()
                        ms = (now - dig["t_stop"]) * 1000
                        pickup_ms.append(ms)
                        if not a.quiet:
                            print("[%7.2fs] drop picked up %.0f ms after STOP_DESTROY" % (now - t0, ms), flush=True)
                        dig["state"] = "done"
                elif pid == cb["block_changed_ack"] and a.survival:
                    if a.debug:
                        print("[debug] block_changed_ack", b.varint(), flush=True)
                elif pid == cb["block_changed_ack"]:
                    seq = b.varint()
                    if break_sent is not None and seq == break_sent[0]:
                        ms = (time.monotonic() - break_sent[1]) * 1000
                        break_ms.append(ms)
                        if not a.quiet:
                            print("[%7.2fs] break #%d acked in %.0f ms"
                                  % (time.monotonic() - t0, seq, ms), flush=True)
                        break_sent = None
                elif pid == cb["chunk_batch_finished"]:
                    c.send(sb["chunk_batch_received"], struct.pack(">f", 20.0))
                elif pid == cb["start_configuration"]:
                    c.send(sb["configuration_acknowledged"])
                    phase = "configuration"
                elif pid == cb["disconnect"]:
                    if stay_until is not None:
                        result(False, "kicked after joining: " + text_of(b))
                    result(False, "kicked while joining: " + text_of(b))

                now = time.monotonic()
                if a.survival:
                    if dig is not None and dig["state"] == "hold" and now >= dig["t_hold_end"]:
                        seq += 1
                        # STOP_DESTROY_BLOCK is ordinal 3 in 26.x (CHANGE_DESTROY_DIRECTION is 1).
                        c.send(sb["player_action"], varint(3) + block_pos(*dig["pos"]) + b"\x01" + varint(seq))
                        dig["t_stop"] = now
                        if not a.quiet:
                            print("[%7.2fs] STOP_DESTROY %s seq %d" % (now - t0, dig["pos"], seq), flush=True)
                        dig["state"] = "wait_air"
                        dig["deadline"] = now + a.dig_timeout
                    elif dig is not None and dig["state"] in ("wait_air", "wait_pickup") and now > dig["deadline"]:
                        if dig["state"] == "wait_air":
                            break_ms.append(float("nan"))
                        pickup_ms.append(None)
                        dig["state"] = "done"
                    if dig is not None and dig["state"] == "done":
                        # Back up onto the surface.
                        hx, hy, hz = dig["pos"]
                        move(hx + 0.5, fpos[1], hz + 0.5)
                        move(*fpos)
                        dig = None
                        break_at = now + 0.5
                    if dig is None and break_plan and break_at is not None and now >= break_at:
                        seq += 1
                        bp = break_plan.pop(0)
                        c.send(sb["player_action"], varint(0) + block_pos(*bp) + b"\x01" + varint(seq))
                        dig = {"pos": bp, "state": "hold", "t_hold_end": now + a.dig_ms / 1000}
                        if not a.quiet:
                            print("[%7.2fs] START_DESTROY %s seq %d" % (now - t0, bp, seq), flush=True)
                        stay_until = max(stay_until, now + 2 * a.dig_timeout + 5)
                elif break_plan and break_sent is None and break_at is not None and now >= break_at:
                    seq = len(break_ms) + 1
                    bp = break_plan.pop(0)
                    # player_action: action START_DESTROY(0), pos, face UP(1), sequence
                    c.send(sb["player_action"], varint(0) + block_pos(*bp) + b"\x01" + varint(seq))
                    break_sent = (seq, now)
                    break_at = now + 0.5
                    stay_until = max(stay_until, now + 5)

                if stay_until is None and pos is not None and pos in chunks:
                    mark("joined")
                    c.send(sb["player_loaded"])
                    stay_until = time.monotonic() + a.stay
                    if a.breaks and a.survival and a.rcon:
                        import os
                        X, Y, Z = int(fpos[0] // 1), 200, int(fpos[2] // 1)
                        out = rcon(a.host, a.rcon, os.environ.get("MCBOT_RCON_PASS", ""), [
                            "fill %d %d %d %d %d %d stone" % (X - 2, Y - 2, Z - 2, X + 2, Y - 2, Z + 2),
                            "fill %d %d %d %d %d %d dirt" % (X - 2, Y - 1, Z - 2, X + 2, Y - 1, Z + 2),
                            "fill %d %d %d %d %d %d air" % (X - 2, Y, Z - 2, X + 2, Y + 2, Z + 2),
                            "tp %s %.1f %d %.1f" % (a.name, X + 0.5, Y, Z + 0.5)])
                        if not a.quiet:
                            print("[%7.2fs] rcon: %s" % (time.monotonic() - t0, " | ".join(out)), flush=True)
                        await_platform = (X + 0.5, Y, Z + 0.5)
                    elif a.breaks and a.survival:
                        plan_survival()
                    elif a.breaks:
                        bx, by, bz = int(fpos[0] // 1), int(fpos[1] // 1) - 1, int(fpos[2] // 1)
                        ring = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1),
                                (2, 0), (-2, 0), (0, 2), (0, -2)]
                        break_plan = [(bx + dx, by - (i // len(ring)), bz + dz)
                                      for i, (dx, dz) in ((i, ring[i % len(ring)]) for i in range(a.breaks))]
                        break_at = time.monotonic() + 2.0
                    if not a.quiet:
                        print("[%7.2fs] staying connected %.0fs (chunks so far: %d)"
                              % (marks["joined"], a.stay, len(chunks)), flush=True)
    except socket.timeout:
        if stay_until is not None:
            result(True)
        result(False, "no data from server for %.0fs (phase=%s)" % (c.s.gettimeout(), phase))
    except (ConnectionError, OSError) as e:
        if stay_until is not None and time.monotonic() > stay_until:
            result(True)
        result(False, "connection lost (phase=%s): %s" % (phase, e))


if __name__ == "__main__":
    main()
