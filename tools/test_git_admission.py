"""Real Git admission fixtures; Python reference, not native Rust execution."""
import os
import pathlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch
from pr_snapshot import snapshot

class GitAdmission(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.name', 'fixture')
        self.git('config', 'user.email', 'fixture@example.invalid')
        (self.root/'f.atto').write_text('fnc main(): int { return 42; }\n')
        self.git('add', 'f.atto')
        self.git('commit', '-qm', 'root')
        self.o = self.git('rev-parse', 'HEAD')
        self.tree = self.git('rev-parse', 'HEAD^{tree}')

    def git(self, *args):
        return subprocess.check_output(['git','-C',str(self.root),*args],stderr=subprocess.PIPE).decode().strip()

    def commit(self, label, *parents):
        argv = ['commit-tree',self.tree]
        for p in parents: argv += ['-p',p]
        return self.git(*argv,'-m',label)

    def snap(self, base, head):
        return snapshot(str(self.root),'atto-lang/example',1,base,head)

    def test_criss_cross(self):
        a,b = self.commit('a',self.o),self.commit('b',self.o)
        x,y = self.commit('x',a,b),self.commit('y',b,a)
        self.assertEqual(set(self.git('merge-base','--all',x,y).splitlines()),{a,b})
        with self.assertRaises(ValueError): self.snap(x,y)

    def test_unrelated(self):
        other = self.commit('unrelated')
        with self.assertRaises(ValueError): self.snap(self.o,other)

    def test_replacement_ref_ignored(self):
        a = self.commit('a',self.o)
        other = self.commit('replacement')
        before = self.snap(self.o,a)
        self.git('replace',a,other)
        self.assertEqual(self.snap(self.o,a),before)

    def test_environment_cannot_redirect_repo(self):
        before = self.snap(self.o,self.o)
        with patch.dict(os.environ,{'GIT_DIR':'/nonexistent','GIT_WORK_TREE':'/nonexistent','GIT_OBJECT_DIRECTORY':'/nonexistent','GIT_CONFIG_COUNT':'1','GIT_CONFIG_KEY_0':'core.bare','GIT_CONFIG_VALUE_0':'true'}):
            self.assertEqual(self.snap(self.o,self.o),before)

if __name__ == '__main__': unittest.main()
