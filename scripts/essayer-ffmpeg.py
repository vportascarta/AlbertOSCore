#!/usr/bin/env python3
"""Essaie le ffmpeg de l'image : HTTP, HTTPS, RTSP et RTSPS, son et vidéo.

    scripts/essayer-ffmpeg.py [output/x86_64/target]   celui de l'image, sans la démarrer
    scripts/essayer-ffmpeg.py --poste                  celui de ce poste, pour vérifier l'essai

Tout se passe sur 127.0.0.1. Il faut ffmpeg et openssl sur le poste, pour fabriquer les
fichiers et le certificat.
"""
import functools
import http.server
import pathlib
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
import time

RACINE = pathlib.Path(__file__).resolve().parent.parent


def programme():
    if "--poste" in sys.argv:
        return ["ffmpeg"]
    cible = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else RACINE / "output/x86_64/target")
    # Les bibliothèques de l'image, pas celles du poste.
    return [str(cible / "lib/ld-linux-x86-64.so.2"), "--library-path",
            f"{cible}/lib:{cible}/usr/lib", str(cible / "usr/bin/ffmpeg")]


def chiffrer(prise, dossier):
    contexte = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    contexte.load_cert_chain(dossier / "cert.pem", dossier / "cle.pem")
    return contexte.wrap_socket(prise, server_side=True)


class Fichiers(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def servir_http(dossier, chiffre):
    serveur = http.server.ThreadingHTTPServer(
        ("127.0.0.1", 0), functools.partial(Fichiers, directory=str(dossier)))
    if chiffre:
        serveur.socket = chiffrer(serveur.socket, dossier)
    threading.Thread(target=serveur.serve_forever, daemon=True).start()
    return serveur.server_address[1]


def repondre_rtsp(client):
    """Une caméra réduite au son : PCMU, en paquets RTP dans la connexion elle-même."""
    lecture = client.makefile("rb")
    while ligne := lecture.readline():
        methode, adresse, _ = ligne.decode().split()
        numero = "0"
        while (entete := lecture.readline().decode().strip()):
            nom, _, valeur = entete.partition(":")
            if nom.lower() == "cseq":
                numero = valeur.strip()
        plus, corps = "", ""
        if methode == "OPTIONS":
            plus = "Public: OPTIONS, DESCRIBE, SETUP, PLAY, TEARDOWN\r\n"
        elif methode == "DESCRIBE":
            corps = ("v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=essai\r\nt=0 0\r\n"
                     "m=audio 0 RTP/AVP 0\r\na=control:son\r\n")
            plus = f"Content-Base: {adresse}/\r\nContent-Type: application/sdp\r\n"
        elif methode == "SETUP":
            plus = "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n"
        client.sendall((f"RTSP/1.0 200 OK\r\nCSeq: {numero}\r\nSession: 1\r\n{plus}"
                        f"Content-Length: {len(corps)}\r\n\r\n{corps}").encode())
        if methode == "PLAY":
            break
    for rang in range(500):
        paquet = struct.pack(">BBHII", 0x80, 0, rang, rang * 160, 1) + bytes(range(160))
        client.sendall(b"$\0" + struct.pack(">H", len(paquet)) + paquet)
        time.sleep(0.005)


def servir_rtsp(dossier, chiffre):
    ecoute = socket.create_server(("127.0.0.1", 0))

    def accueillir():
        while True:
            client, _ = ecoute.accept()

            def parler(client=client):
                try:
                    repondre_rtsp(chiffrer(client, dossier) if chiffre else client)
                except OSError:
                    pass  # ffmpeg raccroche dès qu'il a ce qu'il veut
            threading.Thread(target=parler, daemon=True).start()

    threading.Thread(target=accueillir, daemon=True).start()
    return ecoute.getsockname()[1]


def main():
    ffmpeg = programme()
    erreurs = 0
    with tempfile.TemporaryDirectory() as nom:
        dossier = pathlib.Path(nom)
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1",
                        "-keyout", dossier / "cle.pem", "-out", dossier / "cert.pem"],
                       check=True, capture_output=True)
        son = ["-f", "lavfi", "-i", "sine=duration=2"]
        image = ["-f", "lavfi", "-i", "testsrc=duration=2:size=320x180:rate=10"]
        for sortie, options in {
            "son.mp3": son, "son.ogg": [*son, "-c:a", "libvorbis"], "son.flac": son,
            "son.aac": son, "opus.ogg": [*son, "-c:a", "libopus"],
            "h264.mp4": [*image, "-c:v", "libx264", "-pix_fmt", "yuv420p"],
            "h265.mp4": [*image, "-c:v", "libx265", "-pix_fmt", "yuv420p"],
            "hls.m3u8": [*son, "-c:a", "aac", "-hls_time", "1"],
        }.items():
            subprocess.run(["ffmpeg", "-v", "error", *options, dossier / sortie], check=True,
                           stdin=subprocess.DEVNULL, capture_output=True)

        clair, sur = servir_http(dossier, False), servir_http(dossier, True)
        rtsp, rtsps = servir_rtsp(dossier, False), servir_rtsp(dossier, True)
        verifie = ["-tls_verify", "1", "-ca_file", str(dossier / "cert.pem")]
        pcm = ["-t", "1", "-ac", "2", "-ar", "48000", "-f", "f32le"]
        photo = ["-frames:v", "1", "-c:v", "mjpeg", "-f", "image2pipe"]
        # nom, options d'entrée, adresse, sortie, réussite attendue
        essais = [
            *((f"HTTP, {f}", [], f"http://127.0.0.1:{clair}/{f}", pcm, True)
              for f in ("son.mp3", "son.ogg", "opus.ogg", "son.flac", "son.aac", "hls.m3u8")),
            *((f"HTTP, photo de {f}", [], f"http://127.0.0.1:{clair}/{f}", photo, True)
              for f in ("h264.mp4", "h265.mp4")),
            ("HTTPS, son.mp3", verifie, f"https://127.0.0.1:{sur}/son.mp3", pcm, True),
            ("HTTPS, certificat inconnu refusé", ["-tls_verify", "1"],
             f"https://127.0.0.1:{sur}/son.mp3", pcm, False),
            ("RTSP", ["-rtsp_transport", "tcp"], f"rtsp://127.0.0.1:{rtsp}/essai", pcm, True),
            ("RTSPS", ["-rtsp_transport", "tcp", *verifie], f"rtsps://127.0.0.1:{rtsps}/essai", pcm, True),
            ("RTSPS, certificat inconnu refusé", ["-rtsp_transport", "tcp", "-tls_verify", "1"],
             f"rtsps://127.0.0.1:{rtsps}/essai", pcm, False),
        ]
        for nom, entree, adresse, sortie, attendu in essais:
            try:
                fait = subprocess.run([*ffmpeg, "-v", "error", *entree, "-i", adresse, *sortie, "-"],
                                      stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
                donne = fait.returncode == 0 and len(fait.stdout) > 1000
                if sortie is photo:
                    donne = donne and fait.stdout.startswith(b"\xff\xd8")
                detail = fait.stderr.decode(errors="replace").strip()
            except subprocess.TimeoutExpired:
                donne, detail = None, "aucune réponse après 30 s"
            # Un refus doit venir du certificat, pas d'une option inconnue.
            bon = donne is attendu and (attendu or "certificate" in detail.lower())
            erreurs += not bon
            print("ok    " if bon else "ERREUR", nom, "" if bon else f"\n       {detail[-600:]}", flush=True)
    sys.exit(1 if erreurs else 0)


main()
