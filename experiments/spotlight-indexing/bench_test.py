import io
import json
import unittest
from contextlib import redirect_stdout
from unittest.mock import patch

import bench


class CounterTests(unittest.TestCase):
    def test_mac_time(self):
        self.assertEqual(bench.centis('159:31.28'), 957128)
        self.assertEqual(bench.centis('2:39:31.28'), 957128)
        with self.assertRaises(bench.Invalid):
            bench.centis('-')

    def test_pid_reuse_and_exit(self):
        store = ('mds_stores','123','a')
        first = ('mdworker_shared','9','b')
        other = ('mdworker_shared','9','c')
        m = bench.Meter({store:1100})
        self.assertEqual(m.add({store:1110,first:50}),60)
        self.assertEqual(m.add({store:1115}),65)
        self.assertEqual(m.add({store:1120,other:3}),73)
        self.assertEqual(m.total['mdworker_shared'],53)
        with self.assertRaises(bench.Invalid):
            m.add({store:1119})

    def test_missing_and_duplicate(self):
        line = '123 Sat Dec 12 16:55:32 2026 159:31.28 /System/Library/mds'
        data = line + '\n' + line.replace('123 ', '45 ') + '_stores'
        with patch.object(bench, 'output', return_value=data):
            self.assertEqual(sum(bench.snapshot().values()),1914256)
        for incomplete in ('', line, data+'\n'+line):
            with patch.object(bench,'output',return_value=incomplete):
                with self.assertRaises(bench.Invalid):
                    bench.snapshot()

    def test_gap(self):
        proc = unittest.mock.MagicMock()
        proc.wait.return_value = 0
        proc.poll.return_value = 0
        with patch.object(bench,'validate',return_value=[1,2]), patch.object(bench,'identity'), \
                patch.object(bench,'snapshot',return_value={}), \
                patch.object(bench.subprocess,'Popen',return_value=proc), \
                patch.object(bench.time,'monotonic',side_effect=[0,1,2.1]):
            with self.assertRaisesRegex(bench.Invalid,'gap'):
                bench.sample([1,2])


class ScoreTests(unittest.TestCase):
    def test_thresholds(self):
        for a,b in [(30,24),(25,20),(25,19)]:
            self.assertTrue(bench.score([(a,b)]*5)['passed'])
        self.assertFalse(bench.score([(50,44)]*5)['passed'])
        self.assertFalse(bench.score([(5,1)]*5)['passed'])
        self.assertFalse(bench.score([(30,24)]*3+[(30,30)]*2)['passed'])
        self.assertEqual(bench.score([(5,7)]*5)['saved'],-2)

    def test_invalid_pairs(self):
        for pairs in [[], [(30,24)]*4, [(0,0)]*5, [(5,-1)]*5]:
            with self.assertRaises(bench.Invalid):
                bench.score(pairs)

    def test_pair_order_and_output(self):
        calls = []
        log = io.StringIO()
        with patch.object(bench,'sample',side_effect=[dict(cpu=2,files=5),dict(cpu=6,files=5)]), \
                patch.object(bench,'power',return_value='AC Power'), \
                patch.object(bench,'quiet',return_value=.3),patch.object(bench,'probe',return_value=1), \
                redirect_stdout(log):
            data = bench.run_pair(1,'BA',[1,2],lambda mode,change: calls.append((mode,change)))
        self.assertEqual(data,(6,2))
        self.assertEqual([m for m,c in calls if c],['B','A'])
        self.assertNotIn(str(bench.ROOT), log.getvalue())
        for line in log.getvalue().splitlines():
            self.assertNotIn('path',json.loads(line))


if __name__ == '__main__':
    unittest.main()
