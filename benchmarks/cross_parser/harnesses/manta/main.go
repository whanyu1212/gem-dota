package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"math"
	"os"
	"strings"
	"time"

	"github.com/dotabuff/manta"
	"github.com/dotabuff/manta/dota"
)

const (
	sampleIntervalTicks uint32 = 30
	heroPrefix                 = "CDOTA_Unit_Hero_"
)

type benchResult struct {
	Engine           string  `json:"engine"`
	File             string  `json:"file"`
	WallS            float64 `json:"wall_s"`
	EndTick          uint32  `json:"end_tick"`
	CombatLogEntries uint64  `json:"combat_log_entries"`
	HeroSamples      uint64  `json:"hero_samples"`
	CoordChecksum    float64 `json:"coord_checksum"`
}

func getUint(e *manta.Entity, name string) (uint64, bool) {
	if v, ok := e.GetUint64(name); ok {
		return v, true
	}
	if v, ok := e.GetUint32(name); ok {
		return uint64(v), true
	}
	if v, ok := e.GetInt32(name); ok && v >= 0 {
		return uint64(v), true
	}
	return 0, false
}

func runOne(path string) error {
	start := time.Now()
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()

	p, err := manta.NewStreamParser(bufio.NewReaderSize(f, 64*1024))
	if err != nil {
		return err
	}

	var combatLogEntries uint64
	var heroSamples uint64
	var coordChecksum float64
	lastSampleTick := make(map[int32]uint32, 32)

	p.Callbacks.OnCMsgDOTACombatLogEntry(func(_ *dota.CMsgDOTACombatLogEntry) error {
		combatLogEntries++
		return nil
	})
	p.OnGameEvent("dota_combatlog", func(_ *manta.GameEvent) error {
		combatLogEntries++
		return nil
	})

	p.OnEntity(func(e *manta.Entity, op manta.EntityOp) error {
		if !strings.HasPrefix(e.GetClassName(), heroPrefix) {
			return nil
		}
		idx := e.GetIndex()
		if op.Flag(manta.EntityOpDeleted) {
			delete(lastSampleTick, idx)
			return nil
		}
		tick := p.Tick
		if last, ok := lastSampleTick[idx]; ok && tick < last+sampleIntervalTicks {
			return nil
		}
		cx, ok1 := getUint(e, "CBodyComponent.m_cellX")
		cy, ok2 := getUint(e, "CBodyComponent.m_cellY")
		vx, ok3 := e.GetFloat32("CBodyComponent.m_vecX")
		vy, ok4 := e.GetFloat32("CBodyComponent.m_vecY")
		if ok1 && ok2 && ok3 && ok4 {
			x := float64(cx)*128.0 + float64(vx)
			y := float64(cy)*128.0 + float64(vy)
			if !math.IsNaN(x) && !math.IsInf(x, 0) && !math.IsNaN(y) && !math.IsInf(y, 0) {
				coordChecksum += x + y
				heroSamples++
				lastSampleTick[idx] = tick
			}
		}
		return nil
	})

	if err := p.Start(); err != nil {
		return err
	}

	res := benchResult{
		Engine:           "manta",
		File:             path,
		WallS:            time.Since(start).Seconds(),
		EndTick:          p.Tick,
		CombatLogEntries: combatLogEntries,
		HeroSamples:      heroSamples,
		CoordChecksum:    coordChecksum,
	}
	enc := json.NewEncoder(os.Stdout)
	return enc.Encode(res)
}

func main() {
	if len(os.Args) < 2 {
		fmt.Fprintln(os.Stderr, "Usage: manta-bench <replay.dem>...")
		os.Exit(2)
	}
	for _, path := range os.Args[1:] {
		if err := runOne(path); err != nil {
			fmt.Fprintf(os.Stderr, "error parsing %s: %v\n", path, err)
			os.Exit(1)
		}
	}
}
