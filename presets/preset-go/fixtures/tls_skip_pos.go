package tlsconf

import "crypto/tls"

func insecureConfig() *tls.Config {
	return &tls.Config{
		InsecureSkipVerify: true,
	}
}
