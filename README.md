### rodio

[![CI](https://github.com/zerocgo/rodio/actions/workflows/ci.yml/badge.svg)](https://github.com/zerocgo/rodio/actions/workflows/ci.yml)
[![Go Reference](https://pkg.go.dev/badge/github.com/zerocgo/rodio.svg)](https://pkg.go.dev/github.com/zerocgo/rodio)

Zero-`cgo` Go bindings for [`rodio`](https://github.com/RustAudio/rodio) powered by [`scarf`](https://github.com/ekesti/scarf).

Decodes (`WAV`, `MP3`, `FLAC`, `OGG`/`Vorbis`, `AAC`, `MP4`, `ALAC`) and plays back audio through native OS devices (ALSA, CoreAudio, WASAPI) with `CGO_ENABLED=0` across 64-bit `linux`, `darwin`, and `windows` (`amd64` and `arm64`).

#### Usage

```sh
go get github.com/zerocgo/rodio
```

```go
// Enumerate output devices or open the default output device.
devices, _ := rodio.ListOutputDevices()
fmt.Println("output devices:", devices)

out, err := rodio.AudioOutputOpenDefault() // or rodio.AudioOutputOpenDevice(devices[0])
if err != nil {
	log.Fatal(err)
}
defer out.Close()

player, err := out.NewPlayer()
if err != nil {
	log.Fatal(err)
}
defer player.Close()

player.SetVolume(0.8)
if err := player.AppendFile("track.flac"); err != nil { // streams from disk via BufReader
	log.Fatal(err)
}
if err := player.AppendBytesFadeIn(mp3Bytes, 250); err != nil {
	log.Fatal(err)
}
_ = player.TrySeekMs(5_000)

// Cancellable async wait for playback completion.
if err := player.WaitUntilEndAsync(ctx); err != nil {
	log.Fatal(err)
}
```

#### Headless Decoding

Decode audio without opening an OS audio device:

- `rodio.Probe(data)` / `rodio.ProbeReader(r)` — inspect channels, sample rate, and total sample count.
- `rodio.DecodePCM(data)` / `rodio.DecodeReader(r)` — decode any supported format to interleaved `[]float32`.
- `rodio.DecodeF32Into(data, dst)` — zero-copy decode directly into a caller-owned `[]rodio.Sample` buffer (with a zero-allocation fast path for uncompressed PCM16 / Float32 WAV and streaming fallback for MP3/FLAC/OGG/AAC).

#### Benchmarks

Measured on Linux `amd64` (Ryzen 7 PRO 8840HS, Go 1.27.3 `CGO_ENABLED=0`, 5s stereo 44.1 kHz audio, release `cdylib` with `lto = "thin"`):

| Workload (`DecodeF32Into`) | `zerocgo/rodio` | Pure Go | Speedup vs Go |
| --- | ---: | ---: | ---: |
| MP3 decode (192 kbps) | `3.92 ms` (`0 allocs`) | `47.37 ms` (`go-mp3`, `11.1 MB`) | **12.1×** |
| WAV decode (PCM16) | `40.5 µs` (`0 B`) | `384.0 µs` (`encoding/binary`) | **9.5×** |
| FLAC decode | `3.33 ms` (`0 allocs`) | `13.77 ms` (`mewkiz/flac`, `1.82 MB`) | **4.1×** |
| OGG/Vorbis decode | `4.01 ms` (`0 allocs`) | `8.52 ms` (`oggvorbis`, `684 KB`) | **2.1×** |

### License

[MIT](LICENSE). Made by [Ray](https://github.com/so1ve) & [Ekesti Labs](https://github.com/ekesti) with ♥️
