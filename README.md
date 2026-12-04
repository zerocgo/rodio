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
out, err := rodio.AudioOutputOpenDefault()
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
if err := player.AppendBytes(mp3Bytes); err != nil {
	log.Fatal(err)
}
```

For headless decoding without opening an audio device, call `rodio.Probe`, `rodio.DecodePCM`, or `rodio.DecodeF32Into`.

### License

[MIT](LICENSE). Made by [Ray](https://github.com/so1ve) & [Ekesti Labs](https://github.com/ekesti) with ♥️
