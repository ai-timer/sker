package tlsconf

import "crypto/tls"

func secureConfig() *tls.Config {
	return &tls.Config{
		MinVersion: tls.VersionTLS12,
	}
}
