#!/usr/bin/env python3
"""Stage a public site with throwaway signatures for the RPM consumer tests."""
import argparse
import importlib.util
import os
from pathlib import Path
import tempfile
import tomllib

from package_fixtures import archive_key, fixture_rpm
from package_signing import Signer

spec = importlib.util.spec_from_file_location('builder', Path(__file__).with_name('build-repo-site.py'))
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)


def stage(site, dist):
    version = tomllib.loads((builder.ROOT / 'Cargo.toml').read_text())['package']['version']
    site.mkdir()
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        for arch in builder.ARCHES:
            fixture_rpm(root, '0.0.1', arch)
        certificate = root / builder.CERTIFICATE
        with archive_key(root / 'gpg', certificate) as (_, credentials):
            os.environ.update(credentials)
            with Signer(certificate) as signer:
                builder.rpm_repository(site, certificate, signer, [('0.0.1', root), (version, dist)])
        builder.landing(site, certificate, ['v' + version])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--site', required=True, type=Path)
    parser.add_argument('--dist', default=Path('dist'), type=Path)
    args = parser.parse_args()
    stage(args.site, args.dist)
