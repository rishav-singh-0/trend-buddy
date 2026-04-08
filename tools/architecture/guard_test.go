package architecture

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestOnlyDatabaseServiceUsesDirectDatabaseAccess(t *testing.T) {
	root := filepath.Join("..", "..", "services")
	err := filepath.Walk(root, func(path string, info os.FileInfo, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if info.IsDir() {
			return nil
		}
		if filepath.Ext(path) != ".go" {
			return nil
		}
		if strings.Contains(path, string(filepath.Separator)+"database-service"+string(filepath.Separator)) {
			return nil
		}

		body, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		content := string(body)
		for _, forbidden := range []string{
			`"database/sql"`,
			`github.com/jackc/pgx`,
			`github.com/mattn/go-sqlite3`,
			`DB_URL`,
			`DATABASE_SERVICE_POSTGRES_DSN`,
		} {
			if strings.Contains(content, forbidden) {
				t.Fatalf("forbidden database access pattern %q found in %s", forbidden, path)
			}
		}
		return nil
	})
	if err != nil {
		t.Fatalf("walk services: %v", err)
	}
}
