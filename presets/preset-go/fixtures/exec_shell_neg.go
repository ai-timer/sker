package runner

import (
	"context"
	"os/exec"
)

func run(ctx context.Context, target string) ([]byte, error) {
	return exec.CommandContext(ctx, "git", "status", target).CombinedOutput()
}
