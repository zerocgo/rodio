package rodio

import (
	"encoding/binary"
	"io"
	"math"
)

// DecodePCM decodes any supported audio file (WAV, MP3, FLAC, OGG/Vorbis, AAC,
// MP4, etc.) into interleaved float32 samples along with stream metadata.
func DecodePCM(data []byte) ([]float32, AudioInfo, error) {
	info, err := Probe(data)
	if err != nil {
		return nil, AudioInfo{}, err
	}
	raw, err := DecodeF32Pcm(data)
	if err != nil {
		return nil, AudioInfo{}, err
	}
	defer raw.Close()

	b := raw.Bytes()
	n := len(b) / 4
	samples := make([]float32, n)
	for i := range n {
		samples[i] = math.Float32frombits(binary.LittleEndian.Uint32(b[i*4:]))
	}
	info.TotalSamples = uint(n)
	return samples, info, nil
}

// ProbeReader reads all bytes from r and returns audio stream metadata without
// performing a full decode.
func ProbeReader(r io.Reader) (AudioInfo, error) {
	data, err := io.ReadAll(r)
	if err != nil {
		return AudioInfo{}, err
	}
	return Probe(data)
}

// DecodeReader reads all bytes from r and decodes the audio stream into
// interleaved float32 samples along with stream metadata.
func DecodeReader(r io.Reader) ([]float32, AudioInfo, error) {
	data, err := io.ReadAll(r)
	if err != nil {
		return nil, AudioInfo{}, err
	}
	return DecodePCM(data)
}
