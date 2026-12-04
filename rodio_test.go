package rodio_test

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"math"
	"os"
	"path/filepath"
	"testing"
	"time"

	scarf "github.com/ekesti/scarf/runtime"
	"github.com/zerocgo/rodio"
)

func initTestLib(t *testing.T) {
	t.Helper()
	if libPath := os.Getenv("SCARF_TEST_LIB"); libPath != "" {
		if err := rodio.Init(scarf.WithPath(libPath)); err != nil {
			t.Fatalf("rodio.Init(WithPath): %v", err)
		}
		return
	}
	if err := rodio.Init(); err != nil {
		if os.Getenv("SCARF_REQUIRE_EMBEDDED") != "" {
			t.Fatalf("rodio.Init (embedded required): %v", err)
		}
		t.Skipf("SCARF_TEST_LIB not set and no embedded library available: %v", err)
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

func makeMonoPCM8WAV(sampleRate uint32, samples []uint8) []byte {
	dataLen := uint32(len(samples))
	buf := make([]byte, 44+dataLen)
	copy(buf[0:4], "RIFF")
	binary.LittleEndian.PutUint32(buf[4:8], 36+dataLen)
	copy(buf[8:12], "WAVE")
	copy(buf[12:16], "fmt ")
	binary.LittleEndian.PutUint32(buf[16:20], 16)
	binary.LittleEndian.PutUint16(buf[20:22], 1)
	binary.LittleEndian.PutUint16(buf[22:24], 1)
	binary.LittleEndian.PutUint32(buf[24:28], sampleRate)
	binary.LittleEndian.PutUint32(buf[28:32], sampleRate)
	binary.LittleEndian.PutUint16(buf[32:34], 1)
	binary.LittleEndian.PutUint16(buf[34:36], 8)
	copy(buf[36:40], "data")
	binary.LittleEndian.PutUint32(buf[40:44], dataLen)
	copy(buf[44:], samples)
	return buf
}

func TestProbeAndDecodeWAV(t *testing.T) {
	initTestLib(t)

	wav := makeMonoWAV(48000, []int16{0, 16384, -16384, 32767})
	info, err := rodio.Probe(wav)
	if err != nil {
		t.Fatalf("Probe: %v", err)
	}
	if info.Channels != 1 || info.SampleRate != 48000 || info.TotalSamples != 4 {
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

	// Zero-copy fast PCM16 WAV DecodeF32Into + BufferTooSmall contract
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

	// Non-PCM16 WAV hits streaming rodio::Decoder fallback path
	pcm8 := makeMonoPCM8WAV(22050, []uint8{128, 192, 64, 255})
	_, err = rodio.DecodeF32Into(pcm8, make([]rodio.Sample, 2))
	if !errors.As(err, &tooSmall) || tooSmall.Need != 4 || tooSmall.Got != 2 {
		t.Fatalf("expected BufferTooSmall(4, 2) on PCM8 fallback, got %T %v", err, err)
	}
	pcm8Dst := make([]rodio.Sample, 4)
	pcm8Info, err := rodio.DecodeF32Into(pcm8, pcm8Dst)
	if err != nil {
		t.Fatalf("DecodeF32Into(PCM8): %v", err)
	}
	if pcm8Info.SampleRate != 22050 || pcm8Info.TotalSamples != 4 || pcm8Dst[1].Value < 0.4 {
		t.Fatalf("unexpected PCM8 decode result: info=%+v dst=%+v", pcm8Info, pcm8Dst)
	}

	// io.Reader helpers
	readerInfo, err := rodio.ProbeReader(bytes.NewReader(wav))
	if err != nil {
		t.Fatalf("ProbeReader: %v", err)
	}
	if readerInfo != info {
		t.Fatalf("ProbeReader mismatch: got %+v, want %+v", readerInfo, info)
	}

	readerSamples, readerDecInfo, err := rodio.DecodeReader(bytes.NewReader(wav))
	if err != nil {
		t.Fatalf("DecodeReader: %v", err)
	}
	if readerDecInfo.TotalSamples != 4 || len(readerSamples) != 4 || readerSamples[3] < 0.99 {
		t.Fatalf("unexpected DecodeReader result: info=%+v samples=%v", readerDecInfo, readerSamples)
	}

	// Invalid bytes return typed decode error
	_, err = rodio.Probe([]byte("not audio"))
	var decErr rodio.RodioErrorDecode
	if !errors.As(err, &decErr) {
		t.Fatalf("expected RodioErrorDecode, got %T %v", err, err)
	}
}

func TestListOutputDevicesAndOpenDevice(t *testing.T) {
	initTestLib(t)

	devices, err := rodio.ListOutputDevices()
	if err != nil {
		var devErr rodio.RodioErrorDevice
		if !errors.As(err, &devErr) {
			t.Fatalf("expected RodioErrorDevice when listing devices fails, got %T %v", err, err)
		}
		t.Logf("ListOutputDevices returned headless device error: %v", err)
	} else {
		t.Logf("discovered %d output device(s)", len(devices))
	}

	// Non-existent device must return RodioErrorDevice
	_, err = rodio.AudioOutputOpenDevice("__zerocgo_rodio_nonexistent_device__")
	var devErr rodio.RodioErrorDevice
	if !errors.As(err, &devErr) {
		t.Fatalf("expected RodioErrorDevice for missing device, got %T %v", err, err)
	}
}

func TestPlayerControls(t *testing.T) {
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

	// Empty player WaitUntilEndAsync completes immediately
	if err := player.WaitUntilEndAsync(context.Background()); err != nil {
		t.Fatalf("WaitUntilEndAsync(empty): %v", err)
	}

	player.Pause()
	if !player.IsPaused() {
		t.Fatal("expected player to be paused")
	}
	player.SetVolume(0.5)
	if math.Abs(float64(player.Volume())-0.5) > 1e-4 {
		t.Fatalf("unexpected volume: %v", player.Volume())
	}
	player.SetSpeed(1.25)
	if math.Abs(float64(player.Speed())-1.25) > 1e-4 {
		t.Fatalf("unexpected speed: %v", player.Speed())
	}
	if pos := player.PositionMs(); pos != 0 {
		t.Fatalf("expected initial PositionMs == 0, got %d", pos)
	}

	// Missing file returns RodioErrorIo
	err = player.AppendFile(filepath.Join(t.TempDir(), "missing.wav"))
	var ioErr rodio.RodioErrorIo
	if !errors.As(err, &ioErr) {
		t.Fatalf("expected RodioErrorIo for missing file, got %T %v", err, err)
	}

	// Stream a 500ms silent WAV from disk via AppendFile
	halfSec := makeMonoWAV(44100, make([]int16, 22050))
	wavPath := filepath.Join(t.TempDir(), "silence.wav")
	if err := os.WriteFile(wavPath, halfSec, 0o600); err != nil {
		t.Fatalf("WriteFile: %v", err)
	}
	if err := player.AppendFile(wavPath); err != nil {
		t.Fatalf("AppendFile: %v", err)
	}
	if player.IsEmpty() || player.Len() != 1 {
		t.Fatalf("expected queue len 1, got empty=%v len=%d", player.IsEmpty(), player.Len())
	}

	// Seek inside the queued seekable WAV source
	if err := player.TrySeekMs(100); err != nil {
		t.Fatalf("TrySeekMs(100): %v", err)
	}
	if pos := player.PositionMs(); pos < 50 {
		t.Fatalf("expected PositionMs >= 50 after seek to 100ms, got %d", pos)
	}

	// Queue additional sources with fade-in and looping
	shortWav := makeMonoWAV(44100, make([]int16, 4410))
	if err := player.AppendBytesFadeIn(shortWav, 50); err != nil {
		t.Fatalf("AppendBytesFadeIn: %v", err)
	}
	if err := player.AppendBytesLooped(shortWav); err != nil {
		t.Fatalf("AppendBytesLooped: %v", err)
	}
	if player.Len() != 3 {
		t.Fatalf("expected queue len 3, got %d", player.Len())
	}

	// WaitUntilEndAsync respects context cancellation while paused/non-empty
	cancelCtx, cancel := context.WithTimeout(context.Background(), 35*time.Millisecond)
	defer cancel()
	err = player.WaitUntilEndAsync(cancelCtx)
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("expected context.DeadlineExceeded from WaitUntilEndAsync, got %v", err)
	}

	// Stopping empties the queue and wakes WaitUntilEndAsync cleanly
	waitCtx, waitCancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer waitCancel()
	doneCh := make(chan error, 1)
	go func() {
		doneCh <- player.WaitUntilEndAsync(waitCtx)
	}()
	time.Sleep(20 * time.Millisecond)
	player.Stop()

	if err := <-doneCh; err != nil {
		t.Fatalf("WaitUntilEndAsync after Stop: %v", err)
	}
	if !player.IsEmpty() {
		t.Fatal("expected player to be empty after Stop")
	}
}
