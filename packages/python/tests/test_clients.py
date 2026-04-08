from pathlib import Path
import unittest


class SharedClientsTest(unittest.TestCase):
    def test_generated_database_client_files_exist(self) -> None:
        root = Path(__file__).resolve().parents[1] / "src" / "trendbuddy" / "database" / "v1"

        self.assertTrue((root / "database_pb2.py").exists())
        self.assertTrue((root / "database_pb2_grpc.py").exists())
