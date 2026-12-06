# Test fixtures

`test-root.der` and `test-origin.p12` are an isolated test CA and server identity with a public test-only key. Tests add the CA to a private connector instance. The proxy terminates the tunnel locally and makes no external connection. The InnerTube fixture pins the simulated API and CDN hostnames to the proxy's test target. The leaf certificate expires in December 2044. Never install this CA in a system trust store.

`tone.webm` and `tone.m4a` are source-owned, synthetic mono tones distributed under this repository's license. To regenerate them with FFmpeg, run these commands from this directory:

```powershell
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=48000:duration=0.25' -map_metadata -1 -c:a libopus tone.webm
ffmpeg -f lavfi -i 'sine=frequency=660:sample_rate=48000:duration=0.25' -map_metadata -1 -c:a aac -profile:a aac_low -movflags +faststart tone.m4a
```
