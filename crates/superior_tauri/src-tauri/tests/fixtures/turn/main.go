// An authenticated local TURN server for the Rust integration test.
package main

import (
	"fmt"
	"log"
	"net"
	"os"
	"os/signal"
	"syscall"

	"github.com/pion/turn/v4"
)

const (
	username = "rtc-test"
	realm    = "superiorteams.test"
	password = "local-fixture"
)

func main() {
	conn, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		log.Fatal(err)
	}
	defer conn.Close()
	key := turn.GenerateAuthKey(username, realm, password)
	server, err := turn.NewServer(turn.ServerConfig{
		Realm: realm,
		AuthHandler: func(user, requestedRealm string, _ net.Addr) ([]byte, bool) {
			if user == username && requestedRealm == realm {
				return key, true
			}
			return nil, false
		},
		PacketConnConfigs: []turn.PacketConnConfig{{
			PacketConn: conn,
			RelayAddressGenerator: &turn.RelayAddressGeneratorStatic{
				RelayAddress: net.IPv4(127, 0, 0, 1),
				Address:      "127.0.0.1",
			},
			PermissionHandler: func(_ net.Addr, peer net.IP) bool {
				return peer.IsLoopback()
			},
		}},
		EventHandler: turn.EventHandler{
			OnAllocationCreated: func(_, _ net.Addr, _, _, _ string, _ net.Addr, _ int) {
				fmt.Println("allocated")
			},
			OnAllocationDeleted: func(_, _ net.Addr, _, _, _ string) {
				fmt.Println("released")
			},
		},
	})
	if err != nil {
		log.Fatal(err)
	}
	defer server.Close()

	signals := make(chan os.Signal, 1)
	signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
	defer signal.Stop(signals)
	fmt.Println(conn.LocalAddr())
	<-signals
}
