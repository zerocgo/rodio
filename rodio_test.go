package rodio_test

import (
	"encoding/binary"
	"errors"
	"math"
	"os"
	"testing"

	scarf "github.com/ekesti/scarf/runtime"
	"github.com/zerocgo/rodio"
)

func initTestLib(t *testing.T) {
	t.Helper()
	libPath := os.Getenv("SCARF_TEST_LIB")
	if libPath == "" {
		t.Skip("SCARF_TEST_LIB not set")
	}
	if err := rodio.Init(scarf.WithPath(libPath)); err != nil {
		t.Fatalf("rodio.Init: %v", err)
	}
}

func makeMonoWAV(sampleRate uint32, samples []int16) []byte {
	dataLen := uint32(len(samples) * 2)
	buf := make([]byte, 44+dataLen)
	copy(buf[0:4], "RIFF")
	binary.LittleEndian.PutUint32(buf[4:8], 36+dataLen)
	copy(buf[8:12], "WAVE")
	copy(buf[12:16], "fmt ")
	binary.LittleEndian.PutUint32(buf[16:20], 16)
	binary.LittleEndian.PutUint16(buf[20:22], 1)
	binary.LittleEndian.PutUint16(buf[22:24], 1)
	binary.LittleEndian.PutUint32(buf[24:28], sampleRate)
	binary.LittleEndian.PutUint32(buf[28:32], sampleRate*2)
	binary.LittleEndian.PutUint16(buf[32:34], 2)
	binary.LittleEndian.PutUint16(buf[34:36], 16)
	copy(buf[36:40], "data")
	binary.LittleEndian.PutUint32(buf[40:44], dataLen)
	for i, s := range samples {
		binary.LittleEndian.PutUint16(buf[44+i*2:], uint16(s))
	}
	return buf
}

func TestProbeAndDecodeWAV(t *testing.T) {
	initTestLib(t)

	wav := makeMonoWAV(48000, []int16{0, 16384, -16384, 32767})
	info, err := rodio.Probe(wav)
	if err != nil {
		t.Fatalf("Probe: %v", err)
	}
	if info.Channels != 1 || info.SampleRate != 48000 {
		t.Fatalf("unexpected AudioInfo: %+v", info)
	}

	samples, decInfo, err := rodio.DecodePCM(wav)
	if err != nil {
		t.Fatalf("DecodePCM: %v", err)
	}
	if decInfo.TotalSamples != 4 || len(samples) != 4 {
		t.Fatalf("unexpected decoded length: info=%+v len=%d", decInfo, len(samples))
	}
	if math.Abs(float64(samples[1])-0.5) > 1e-3 || math.Abs(float64(samples[2])+0.5) > 1e-3 {
		t.Fatalf("unexpected decoded samples: %v", samples)
	}

	// Zero-copy DecodeF32Into + BufferTooSmall contract
	_, err = rodio.DecodeF32Into(wav, make([]rodio.Sample, 2))
	var tooSmall rodio.RodioErrorBufferTooSmall
	if !errors.As(err, &tooSmall) {
		t.Fatalf("expected RodioErrorBufferTooSmall, got %T %v", err, err)
	}
	if tooSmall.Need != 4 || tooSmall.Got != 2 {
		t.Fatalf("unexpected BufferTooSmall fields: %+v", tooSmall)
	}

	dst := make([]rodio.Sample, tooSmall.Need)
	intoInfo, err := rodio.DecodeF32Into(wav, dst)
	if err != nil {
		t.Fatalf("DecodeF32Into: %v", err)
	}
	if intoInfo.TotalSamples != 4 || dst[3].Value < 0.99 {
		t.Fatalf("unexpected DecodeF32Into result: info=%+v dst=%+v", intoInfo, dst)
	}

	// Invalid bytes return typed decode error
	_, err = rodio.Probe([]byte("not audio"))
	var decErr rodio.RodioErrorDecode
	if !errors.As(err, &decErr) {
		t.Fatalf("expected RodioErrorDecode, got %T %v", err, err)
	}
}

func TestAudioOutputOpenHandlesHeadlessCleanly(t *testing.T) {
	initTestLib(t)

	out, err := rodio.AudioOutputOpenDefault()
	if err != nil {
		var devErr rodio.RodioErrorDevice
		if !errors.As(err, &devErr) {
			t.Fatalf("expected RodioErrorDevice when no audio device is available, got %T %v", err, err)
		}
		t.Skipf("no audio output device in test environment: %v", err)
	}
	defer out.Close()

	player, err := out.NewPlayer()
	if err != nil {
		t.Fatalf("NewPlayer: %v", err)
	}
	defer player.Close()

	player.Pause()
	if !player.IsPaused() {
		t.Fatal("expected player to be paused")
	}
	player.SetVolume(0.5)
	if math.Abs(float64(player.Volume())-0.5) > 1e-4 {
		t.Fatalf("unexpected volume: %v", player.Volume())
	}
	wav := makeMonoWAV(44100, []int16{0, 0, 0, 0})
	if err := player.AppendBytes(wav); err != nil {
		t.Fatalf("AppendBytes: %v", err)
	}
	if player.IsEmpty() {
		t.Fatal("expected non-empty player queue")
	}
	player.Stop()
}
