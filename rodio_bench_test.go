package rodio_test

import (
	"encoding/binary"
	"math"
	"testing"

	"github.com/zerocgo/rodio"
)

func makeStereoWAV(sampleRate uint32, seconds int) []byte {
	totalSamples := int(sampleRate) * seconds * 2
	dataLen := uint32(totalSamples * 2)
	buf := make([]byte, 44+dataLen)
	copy(buf[0:4], "RIFF")
	binary.LittleEndian.PutUint32(buf[4:8], 36+dataLen)
	copy(buf[8:12], "WAVE")
	copy(buf[12:16], "fmt ")
	binary.LittleEndian.PutUint32(buf[16:20], 16)
	binary.LittleEndian.PutUint16(buf[20:22], 1)
	binary.LittleEndian.PutUint16(buf[22:24], 2)
	binary.LittleEndian.PutUint32(buf[24:28], sampleRate)
	binary.LittleEndian.PutUint32(buf[28:32], sampleRate*4)
	binary.LittleEndian.PutUint16(buf[32:34], 4)
	binary.LittleEndian.PutUint16(buf[34:36], 16)
	copy(buf[36:40], "data")
	binary.LittleEndian.PutUint32(buf[40:44], dataLen)
	for i := range totalSamples {
		s := int16(math.Sin(float64(i)*0.05) * 24000)
		binary.LittleEndian.PutUint16(buf[44+i*2:], uint16(s))
	}
	return buf
}

func BenchmarkDecodeWAV5sStereoInto(b *testing.B) {
	initTestLib(b)
	wav := makeStereoWAV(44100, 5)
	dst := make([]rodio.Sample, 44100*5*2)
	b.SetBytes(int64(len(wav)))
	b.ResetTimer()
	for b.Loop() {
		if _, err := rodio.DecodeF32Into(wav, dst); err != nil {
			b.Fatalf("DecodeF32Into: %v", err)
		}
	}
}

func BenchmarkStdlibDecodeWAV5sStereo(b *testing.B) {
	wav := makeStereoWAV(44100, 5)
	data := wav[44:]
	n := len(data) / 2
	dst := make([]float32, n)
	b.SetBytes(int64(len(wav)))
	b.ResetTimer()
	for b.Loop() {
		for i := range n {
			s := int16(binary.LittleEndian.Uint16(data[i*2:]))
			dst[i] = float32(s) / 32768.0
		}
	}
}

func BenchmarkProbeWAV(b *testing.B) {
	initTestLib(b)
	wav := makeStereoWAV(44100, 5)
	b.ResetTimer()
	for b.Loop() {
		if _, err := rodio.Probe(wav); err != nil {
			b.Fatalf("Probe: %v", err)
		}
	}
}
