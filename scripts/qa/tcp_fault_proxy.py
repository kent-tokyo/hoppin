"""A TCP proxy that breaks a connection on purpose, for network-fault tests.

usage: tcp_fault_proxy.py LISTEN_PORT TARGET_PORT MODE AFTER_BYTES
MODE: cut (close both ends) or hole (keep them open and pass nothing), after
AFTER_BYTES have been sent to the server. Listens on 127.0.0.1 only.
"""
import socket
import sys
import threading
import time

lp, tp, mode, after = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3], int(sys.argv[4])
srv = socket.socket(); srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); srv.bind(('127.0.0.1', lp)); srv.listen()
state = {'sent': 0, 'broken': False}
def pump(a, b, count):
    try:
        while True:
            d = a.recv(65536)
            if not d: break
            if count:
                state['sent'] += len(d)
                if state['sent'] > after: state['broken'] = True
            if state['broken']:
                if mode == 'cut': break
                time.sleep(3600)
            b.sendall(d)
    except OSError: pass
    for s in (a, b):
        try: s.shutdown(socket.SHUT_RDWR)
        except OSError: pass
while True:
    c, _ = srv.accept()
    s = socket.create_connection(('127.0.0.1', tp))
    if state['broken'] and mode == 'hole': threading.Thread(target=lambda: time.sleep(3600)).start(); continue
    threading.Thread(target=pump, args=(c, s, True), daemon=True).start()
    threading.Thread(target=pump, args=(s, c, False), daemon=True).start()
