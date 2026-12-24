"""mc_rcon.py PORT CMD... — run RCON commands on a local server and print the
replies. The password comes from env MCBOT_RCON_PASS (never on argv).
Reuses the RCON client in mcbot.py (loaded by path: run with python3 -I)."""
import importlib.util
import os
import sys

sys.dont_write_bytecode = True

spec = importlib.util.spec_from_file_location(
    "mcbot", os.path.join(os.path.dirname(os.path.abspath(__file__)), "mcbot.py"))
mcbot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mcbot)

port = int(sys.argv[1])
for reply in mcbot.rcon("127.0.0.1", port, os.environ["MCBOT_RCON_PASS"], sys.argv[2:]):
    print(reply)
