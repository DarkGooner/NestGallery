//go:build !windows

package main

import "fmt"

// Only for testing the unpacking on other systems.
const program = "bin/NestGallery"

type window struct{}

func fail(msg string)       { fmt.Println(msg) }
func showProgress() *window { return &window{} }
func (w *window) set(p int) {}
func (w *window) close()    {}
