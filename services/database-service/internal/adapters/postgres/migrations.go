package postgres

import (
	"context"
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"sort"
)

func (r *Repository) RunMigrations(ctx context.Context) error {
	dir, err := resolveSQLDir(filepath.Join("db", "migrations"))
	if err != nil {
		return err
	}
	return r.runSQLSet(ctx, "schema_migrations", dir)
}

func (r *Repository) RunSeeds(ctx context.Context) error {
	dir, err := resolveSQLDir(filepath.Join("db", "seeds"))
	if err != nil {
		return err
	}
	return r.runSQLSet(ctx, "schema_seeds", dir)
}

func (r *Repository) runSQLSet(ctx context.Context, trackingTable, dir string) error {
	if _, err := r.db.ExecContext(ctx, fmt.Sprintf(`
		CREATE TABLE IF NOT EXISTS %s (
			filename TEXT PRIMARY KEY,
			applied_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
		)
	`, trackingTable)); err != nil {
		return fmt.Errorf("create %s: %w", trackingTable, err)
	}

	entries, err := os.ReadDir(dir)
	if err != nil {
		if os.IsNotExist(err) {
			return nil
		}
		return fmt.Errorf("read %s: %w", dir, err)
	}

	names := make([]string, 0, len(entries))
	for _, entry := range entries {
		if entry.IsDir() || filepath.Ext(entry.Name()) != ".sql" {
			continue
		}
		names = append(names, filepath.Join(dir, entry.Name()))
	}
	sort.Strings(names)

	for _, name := range names {
		var applied string
		err = r.db.QueryRowContext(ctx, fmt.Sprintf("SELECT filename FROM %s WHERE filename = $1", trackingTable), name).Scan(&applied)
		if err == nil {
			continue
		}
		if err != nil && err != sql.ErrNoRows {
			return fmt.Errorf("check %s applied: %w", name, err)
		}

		body, readErr := os.ReadFile(name)
		if readErr != nil {
			return fmt.Errorf("read %s: %w", name, readErr)
		}

		tx, txErr := r.db.BeginTx(ctx, nil)
		if txErr != nil {
			return fmt.Errorf("begin %s: %w", name, txErr)
		}

		if _, execErr := tx.ExecContext(ctx, string(body)); execErr != nil {
			_ = tx.Rollback()
			return fmt.Errorf("apply %s: %w", name, execErr)
		}
		if _, insertErr := tx.ExecContext(ctx, fmt.Sprintf("INSERT INTO %s (filename) VALUES ($1)", trackingTable), name); insertErr != nil {
			_ = tx.Rollback()
			return fmt.Errorf("record %s: %w", name, insertErr)
		}
		if commitErr := tx.Commit(); commitErr != nil {
			return fmt.Errorf("commit %s: %w", name, commitErr)
		}
	}

	return nil
}

func resolveSQLDir(relative string) (string, error) {
	cwd, err := os.Getwd()
	if err != nil {
		return "", fmt.Errorf("get working directory: %w", err)
	}

	candidates := []string{
		filepath.Join(cwd, relative),
		filepath.Join(string(filepath.Separator), "app", relative),
	}
	current := cwd
	for range 8 {
		candidates = append(candidates, filepath.Join(current, relative))
		parent := filepath.Dir(current)
		if parent == current {
			break
		}
		current = parent
	}

	for _, candidate := range candidates {
		if info, statErr := os.Stat(candidate); statErr == nil && info.IsDir() {
			return candidate, nil
		}
	}

	return "", fmt.Errorf("could not locate %s from %s", relative, cwd)
}
