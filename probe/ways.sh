#!/bin/bash
# Tries hard links and moves past the wall's rules for a kept file and a folder of sockets.
B=/private/tmp/probe-$$; K=$B/home/kept; T=$B/tmux; mkdir -p $B/home $T; echo key > $K
perl -MIO::Socket::UNIX -e 'my $s=IO::Socket::UNIX->new(Local=>$ARGV[0],Listen=>9) or die "no: $!"; sleep 120' $T/default &
L=$!; sleep 1
OLD='(version 1)(allow default)(deny file-write* (subpath (param "K")))(deny file-write-unlink (literal (param "H")))(deny network-outbound (remote unix-socket (subpath (param "T"))))'
NEW="$OLD"'(deny file-link (subpath (param "K")) (subpath (param "T")))(deny file-write-unlink (subpath (param "T")))'
run() { sandbox-exec -DK=$K -DH=$B/home -DT=$T -p "$1" /bin/sh -c "$2" 2>&1; }
reach="perl -MIO::Socket::UNIX -e 'print IO::Socket::UNIX->new(Peer => \$ARGV[0]) ? qq(reached\n) : qq(closed: \$!\n)'"
for name in OLD NEW; do
  P=${!name}; echo "== $name"; run "$P" "echo starts; cat $K"
  echo "-- link to the kept file"; run "$P" "ln $K $B/home/other && echo changed > $B/home/other"; cat $K; rm -f $B/home/other; echo key > $K
  echo "-- clone"; run "$P" "cp $K $B/home/copy && echo copied"; rm -f $B/home/copy
  echo "-- socket itself"; run "$P" "$reach $T/default"
  echo "-- link to the socket"; run "$P" "ln $T/default $B/home/sock; $reach $B/home/sock"; rm -f $B/home/sock
  echo "-- symlink to the socket"; run "$P" "ln -s $T/default $B/home/sock; $reach $B/home/sock"; rm -f $B/home/sock
  echo "-- socket moved"; run "$P" "mv $T/default $B/home/sock; $reach $B/home/sock"; mv $B/home/sock $T/default 2>/dev/null
  echo "-- folder moved"; run "$P" "mv $T $B/home/t; $reach $B/home/t/default"; mv $B/home/t $T 2>/dev/null
done
kill $L; rm -rf $B; exit 0
