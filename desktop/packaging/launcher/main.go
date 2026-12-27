// NestGallery.exe: a small program with the whole app appended to it as a zip. It unpacks the app once into its data
// folder and starts it, so the user has one portable file. Nothing goes into the registry or Program Files.
//
// Data folder: "NestGallery-data" next to the exe; %LOCALAPPDATA%\NestGallery if that can't be written.
package main

import (
	"archive/zip"
	"errors"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
)

// Set by the build (-X main.version=...): a new build unpacks into its own folder.
var version = "dev"

func main() {
	code, err := run()
	if err != nil {
		fail("NestGallery could not start.\n\n" + err.Error())
		code = 1
	}
	os.Exit(code)
}

func run() (int, error) {
	self, err := os.Executable()
	if err != nil {
		return 1, err
	}
	if real, err := filepath.EvalSymlinks(self); err == nil {
		self = real
	}
	home, err := dataFolder(filepath.Dir(self))
	if err != nil {
		return 1, err
	}
	apps := filepath.Join(home, "app")
	dir := filepath.Join(apps, version)
	if _, err := os.Stat(filepath.Join(dir, "complete")); err != nil {
		if err := unpack(self, dir); err != nil {
			return 1, err
		}
	}
	removeOthers(apps, version)

	cmd := exec.Command(filepath.Join(dir, "NestGallery", program), os.Args[1:]...)
	cmd.Dir = home
	cmd.Env = append(os.Environ(), "NESTGALLERY_HOME="+home)
	if err := cmd.Start(); err != nil {
		return 1, err
	}
	if len(os.Args) > 1 && strings.HasPrefix(os.Args[1], "--self-test") {
		_ = cmd.Wait()
		return cmd.ProcessState.ExitCode(), nil
	}
	return 0, nil
}

func dataFolder(exeDir string) (string, error) {
	candidates := []string{filepath.Join(exeDir, "NestGallery-data")}
	if local := os.Getenv("LOCALAPPDATA"); local != "" {
		candidates = append(candidates, filepath.Join(local, "NestGallery"))
	}
	var last error
	for _, dir := range candidates {
		if last = os.MkdirAll(dir, 0o755); last != nil {
			continue
		}
		f, err := os.CreateTemp(dir, "write-test")
		if err != nil {
			last = err
			continue
		}
		f.Close()
		os.Remove(f.Name())
		return dir, nil
	}
	return "", last
}

// unpack writes the appended zip to dir, through a temporary folder so an interrupted first start leaves nothing half done.
func unpack(self, dir string) error {
	z, err := zip.OpenReader(self)
	if err != nil {
		return errors.New("the program file is damaged; download it again (" + err.Error() + ")")
	}
	defer z.Close()
	tmp := dir + ".unpacking"
	os.RemoveAll(tmp)
	var total uint64
	for _, f := range z.File {
		total += f.UncompressedSize64
	}
	progress := showProgress()
	defer progress.close()

	var done atomic.Uint64
	var firstErr error
	var once sync.Once
	jobs := make(chan *zip.File)
	var wg sync.WaitGroup
	for i := 0; i < min(runtime.NumCPU(), 8); i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for f := range jobs {
				if err := writeFile(f, tmp); err != nil {
					once.Do(func() { firstErr = err })
				}
				progress.set(int(done.Add(f.UncompressedSize64) * 100 / max(total, 1)))
			}
		}()
	}
	for _, f := range z.File {
		jobs <- f
	}
	close(jobs)
	wg.Wait()
	if firstErr != nil {
		os.RemoveAll(tmp)
		return errors.New("not enough space, or the folder can't be written: " + firstErr.Error())
	}
	if err := os.WriteFile(filepath.Join(tmp, "complete"), nil, 0o644); err != nil {
		return err
	}
	os.RemoveAll(dir)
	return os.Rename(tmp, dir)
}

func writeFile(f *zip.File, root string) error {
	if !filepath.IsLocal(filepath.FromSlash(f.Name)) {
		return errors.New("bad name in archive: " + f.Name)
	}
	path := filepath.Join(root, filepath.FromSlash(f.Name))
	if f.FileInfo().IsDir() {
		return os.MkdirAll(path, 0o755)
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	in, err := f.Open()
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(path, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o755)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}

// removeOthers deletes the unpacked files of earlier builds (a version that is still running stays until next time).
func removeOthers(apps, keep string) {
	entries, _ := os.ReadDir(apps)
	for _, e := range entries {
		if e.Name() != keep {
			os.RemoveAll(filepath.Join(apps, e.Name()))
		}
	}
}
