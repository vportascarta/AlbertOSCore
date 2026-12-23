"""Faux services Wyoming construits avec la bibliothèque officielle (pip install wyoming)."""

import asyncio
import sys
from functools import partial

from wyoming.asr import Transcribe, Transcript, TranscriptChunk, TranscriptStart, TranscriptStop
from wyoming.audio import AudioChunk, AudioStart, AudioStop
from wyoming.error import Error
from wyoming.info import AsrModel, AsrProgram, Attribution, Describe, Info
from wyoming.server import AsyncEventHandler, AsyncTcpServer
from wyoming.tts import Synthesize
from wyoming.wake import Detect, Detection, NotDetected


class Handler(AsyncEventHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.mode = self.language = None
        self.received = 0

    async def handle_event(self, event):
        if Describe.is_type(event.type):
            author = Attribution(name="test", url="http://localhost")
            model = AsrModel("petit", author, True, "modèle", "1", ["fr"])
            program = AsrProgram("faux", author, True, "reconnaissance", "1", [model])
            await self.write_event(Info(asr=[program]).event())
        elif Transcribe.is_type(event.type):
            self.mode = "asr"
            self.language = Transcribe.from_event(event).language
            if self.language == "xx":
                await self.write_event(Error("langue inconnue", "bad-language").event())
                return False
        elif Detect.is_type(event.type):
            self.mode = "wake"
        elif AudioStart.is_type(event.type):
            assert AudioStart.from_event(event).rate == 16000
        elif AudioChunk.is_type(event.type):
            self.received += len(AudioChunk.from_event(event).audio)
            if self.mode == "wake" and self.received >= 6400:
                await self.write_event(Detection(name="ok_nabu").event())
                return False
        elif AudioStop.is_type(event.type):
            if self.mode == "wake":
                await self.write_event(NotDetected().event())
            else:
                await self.write_event(TranscriptStart(language="fr").event())
                await self.write_event(TranscriptChunk("allume").event())
                text = f" allume le salon ({self.received} octets, {self.language}) "
                await self.write_event(Transcript(text, language="fr").event())
                await self.write_event(TranscriptStop().event())
            return False
        elif Synthesize.is_type(event.type):
            request = Synthesize.from_event(event)
            if request.text == "erreur":
                await self.write_event(Error("voix absente").event())
                return False
            if request.text == "ferme":
                return False
            if request.text == "lent":
                await asyncio.sleep(10)
                return False
            voice = request.voice.name if request.voice else None
            rate = 22050 if voice == "fr_FR-siwis-medium" else 16000
            await self.write_event(AudioStart(rate, 2, 1).event())
            for index in range(3):
                await self.write_event(AudioChunk(rate, 2, 1, bytes([index]) * 2048).event())
            await self.write_event(AudioStop().event())
            return False
        return True


async def main():
    server = AsyncTcpServer("127.0.0.1", int(sys.argv[1]))
    await server.run(partial(Handler))


asyncio.run(main())
