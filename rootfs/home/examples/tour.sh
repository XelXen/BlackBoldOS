# what the shell can do. run it with: examples/tour.sh
echo "the five biggest programs:"
ls -l /bin | sort -rn | head -5

echo; echo "commands that can take a line number:"
grep -l "line number" /share/help/* > found.txt
cat found.txt; rm found.txt

echo; echo "the first primes, from a crisp program:"
examples/sieve.crisp 30 && echo "that went well" || echo "that did not work"

echo; echo "count to three in the background:"
seq 3 &
wait
