// Asks the cron package of Kubernetes for the answers.
package main

import (
	"bufio"
	"fmt"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/robfig/cron/v3"
)

func answer(zone string, first, last int64, most int, text string) string {
	location, err := time.LoadLocation(zone)
	if err != nil {
		panic(err)
	}
	schedule, err := cron.ParseStandard(text)
	if err != nil {
		return "invalid"
	}
	var runs []string
	at := time.Unix(first, 0).In(location)
	for len(runs) < most {
		at = schedule.Next(at)
		if at.IsZero() || at.Unix() > last {
			break
		}
		runs = append(runs, strconv.FormatInt(at.Unix(), 10))
	}
	return strings.Join(runs, " ")
}

func main() {
	lines := bufio.NewScanner(os.Stdin)
	for lines.Scan() {
		fields := strings.Split(lines.Text(), "\t")
		first, _ := strconv.ParseInt(fields[2], 10, 64)
		last, _ := strconv.ParseInt(fields[3], 10, 64)
		most, _ := strconv.Atoi(fields[4])
		fmt.Printf("%s\t%s\n", lines.Text(), answer(fields[0], first, last, most, fields[5]))
	}
}
