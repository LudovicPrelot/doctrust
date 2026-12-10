"""Tests de tools/fixtures/validate.py (docs/reference-php-et-memoire.md § X1.1).

Lancement : sh tools/fixtures/tests/validate_test.sh (Python standard en conteneur).
Chaque test construit un corpus synthétique minimal valide, le dégrade d'un seul
défaut et vérifie le code retour et le message du validateur.
"""

import contextlib
import copy
import io
import json
import pathlib
import shutil
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(HERE.parent))

import validate  # noqa: E402

LEDGER = {
    "schema_version": 1,
    "id": "ledger-v1",
    "description": "Journal synthétique minimal.",
    "dialects": {
        "sqlite": {"schema": ["CREATE TABLE ledger_entry (id INTEGER PRIMARY KEY, label TEXT NULL)"]},
        "postgres": {"schema": ["CREATE TABLE ledger_entry (id BIGINT PRIMARY KEY, label TEXT NULL)"]},
    },
    "tables": {
        "ledger_entry": {
            "columns": {
                "id": {"type": "integer", "nullable": False},
                "label": {"type": "text", "nullable": True},
            },
            "primary_key": ["id"],
        }
    },
    "initial_state": {"ledger_entry": {"columns": ["id", "label"], "values": [[1, "un"]]}},
    "entities": {
        "Entry": {"table": "ledger_entry", "id": "id", "fields": {"label": "label"}}
    },
}

CASE = {
    "schema_version": 1,
    "id": "dbal.transactions.commit-one",
    "layer": "dbal",
    "title": "Une transaction validée publie son écriture",
    "covers": ["simple-transaction"],
    "fixture": "ledger-v1",
    "engines": ["sqlite", "postgres"],
    "requires": ["transactions", "savepoints"],
    "seed": 1,
    "operations": [
        {"op": "begin", "expect": {"depth": 1}},
        {"op": "exec", "sql": "INSERT INTO ledger_entry (id, label) VALUES (?, ?)", "params": [2, "deux"], "expect": {"affected": 1}},
        {"op": "savepoint", "name": "inner", "expect": {"depth": 2}},
        {"op": "rollback_savepoint", "name": "inner", "expect": {"depth": 1}},
        {"op": "commit", "expect": {"depth": 0, "commit_outcome": "committed"}},
        {"op": "state", "expect": {"state": {"ledger_entry": {"order": "sequence", "columns": ["id", "label"], "values": [[1, "un"], [2, "deux"]]}}}},
    ],
}

ORM_CASE = {
    "schema_version": 1,
    "id": "orm.identity.same-handle",
    "layer": "orm",
    "title": "Deux lectures rendent le même handle",
    "covers": ["identity"],
    "fixture": "ledger-v1",
    "engines": ["sqlite"],
    "requires": ["orm"],
    "seed": 1,
    "operations": [
        {"op": "find", "entity": "Entry", "id": 1, "save_as": "first", "expect": {"entity": {"type": "Entry", "fields": {"label": "un"}}}},
        {"op": "find", "entity": "Entry", "id": 1, "expect": {"same_as": "first"}},
    ],
}

COVERAGE = {"schema_version": 1, "layers": {"dbal": ["simple-transaction"], "orm": ["identity"]}}


class Corpus:
    """Arbre jetable : schémas du dépôt, un jeu, un cas DBAL, un cas ORM."""

    def __init__(self) -> None:
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.dir = self.tmp / "contracts" / "fixtures"
        (self.dir / "datasets").mkdir(parents=True)
        (self.dir / "dbal").mkdir()
        (self.dir / "orm").mkdir()
        for name in ("case.schema.json", "dataset.schema.json"):
            shutil.copy(ROOT / "contracts" / "fixtures" / name, self.dir / name)
        self.dataset = copy.deepcopy(LEDGER)
        self.case = copy.deepcopy(CASE)
        self.orm = copy.deepcopy(ORM_CASE)
        self.coverage = copy.deepcopy(COVERAGE)

    def write(self) -> None:
        self.put("datasets/ledger-v1.json", self.dataset)
        self.put("dbal/transactions.commit-one.json", self.case)
        self.put("orm/identity.same-handle.json", self.orm)
        self.put("coverage.json", self.coverage)

    def put(self, relative: str, document: dict) -> None:
        path = self.dir / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(document, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    def run(self, *extra: str) -> tuple[int, str]:
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = validate.main(["--root", str(self.tmp), *extra])
        return code, out.getvalue() + err.getvalue()

    def close(self) -> None:
        shutil.rmtree(self.tmp)


class ValidateTest(unittest.TestCase):
    def setUp(self) -> None:
        self.corpus = Corpus()
        self.addCleanup(self.corpus.close)

    def assert_rejected(self, fragment: str) -> None:
        self.corpus.write()
        code, output = self.corpus.run()
        self.assertEqual(code, 1, output)
        self.assertIn(fragment, output)

    # --- corpus valides ----------------------------------------------------------

    def test_minimal_corpus_is_valid(self) -> None:
        self.corpus.write()
        code, output = self.corpus.run()
        self.assertEqual(code, 0, output)
        self.assertIn("validate: ok (2 cas, 1 jeux", output)

    def test_versioned_corpus_is_valid(self) -> None:
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = validate.main(["--root", str(ROOT)])
        self.assertEqual(code, 0, out.getvalue() + err.getvalue())

    def test_unknown_option_is_a_usage_error(self) -> None:
        self.corpus.write()
        code, _ = self.corpus.run("--nope")
        self.assertEqual(code, 2)

    # --- schéma ------------------------------------------------------------------

    def test_invalid_json_names_the_file(self) -> None:
        self.corpus.write()
        (self.corpus.dir / "dbal" / "transactions.commit-one.json").write_text("{", encoding="utf-8")
        code, output = self.corpus.run()
        self.assertEqual(code, 1)
        self.assertIn("dbal/transactions.commit-one.json: JSON invalide", output)

    def test_unexpected_property_is_rejected(self) -> None:
        self.corpus.case["extra"] = 1
        self.assert_rejected("propriété inattendue « extra »")

    def test_unknown_operation_is_rejected(self) -> None:
        self.corpus.case["operations"][1]["op"] = "teleport"
        self.assert_rejected("operations/1/op")

    def test_unsafe_integer_must_be_a_typed_string(self) -> None:
        self.corpus.case["operations"][1]["params"] = [9223372036854775807, "x"]
        self.assert_rejected("operations/1/params/0")

    def test_safe_integer_as_typed_string_is_not_canonical(self) -> None:
        self.corpus.case["operations"][1]["params"] = [{"integer": "5"}, "x"]
        self.assert_rejected("forme non canonique")

    def test_out_of_range_typed_integer_is_rejected(self) -> None:
        self.corpus.case["operations"][1]["params"] = [{"integer": "9223372036854775808"}, "x"]
        self.assert_rejected("hors des entiers signés de 64 bits")

    def test_impossible_date_is_rejected(self) -> None:
        self.corpus.case["operations"][1]["params"] = [3, {"date": "2026-02-30"}]
        self.assert_rejected("date invalide")

    # --- cohérence du corpus -----------------------------------------------------

    def test_id_must_match_its_path(self) -> None:
        self.corpus.case["id"] = "dbal.transactions.other-name"
        self.assert_rejected("chemin attendu dbal/transactions.other-name.json")

    def test_layer_must_match_its_id(self) -> None:
        self.corpus.case["layer"] = "orm"
        self.assert_rejected("couche « orm » différente du préfixe")

    def test_unknown_dataset_is_rejected(self) -> None:
        self.corpus.case["fixture"] = "missing-v1"
        self.assert_rejected("jeu inconnu « missing-v1 »")

    def test_engine_without_dialect_is_rejected(self) -> None:
        del self.corpus.dataset["dialects"]["postgres"]
        self.assert_rejected("moteur « postgres » absent du jeu ledger-v1")

    def test_dialect_sql_must_cover_every_engine(self) -> None:
        self.corpus.case["operations"][1]["sql"] = {"sqlite": "INSERT INTO ledger_entry (id, label) VALUES (?, ?)"}
        self.assert_rejected("SQL sans texte pour postgres")

    def test_row_width_must_match_columns(self) -> None:
        state = self.corpus.case["operations"][5]["expect"]["state"]["ledger_entry"]
        state["values"][1] = [2]
        self.assert_rejected("1 valeurs pour 2 colonnes")

    def test_unknown_table_in_state_is_rejected(self) -> None:
        expect = self.corpus.case["operations"][5]["expect"]
        expect["state"]["ghost"] = expect["state"].pop("ledger_entry")
        self.assert_rejected("table inconnue « ghost »")

    def test_case_without_observation_is_rejected(self) -> None:
        self.corpus.case["operations"].pop()
        for operation in self.corpus.case["operations"]:
            operation.pop("expect", None)
        self.assert_rejected("aucun point d'observation")

    # --- transactions --------------------------------------------------------------

    def test_commit_without_begin_is_rejected(self) -> None:
        del self.corpus.case["operations"][0]
        self.assert_rejected("savepoint hors transaction")

    def test_savepoint_names_must_nest(self) -> None:
        self.corpus.case["operations"][3]["name"] = "other"
        self.assert_rejected("savepoint « other » n'est pas le plus interne")

    def test_depth_expectation_must_match_nesting(self) -> None:
        self.corpus.case["operations"][2]["expect"]["depth"] = 3
        self.assert_rejected("profondeur attendue 3, imbrication 2")

    def test_open_transaction_at_end_is_rejected(self) -> None:
        del self.corpus.case["operations"][4]
        self.assert_rejected("transaction encore ouverte")

    def test_savepoint_requires_its_capability(self) -> None:
        self.corpus.case["requires"] = ["transactions"]
        self.assert_rejected("capacité « savepoints » non déclarée")

    def test_ref_must_be_saved_before_use(self) -> None:
        self.corpus.case["operations"][1]["params"] = [{"ref": "later"}, "x"]
        self.assert_rejected("référence « later » non définie")

    # --- ORM -----------------------------------------------------------------------

    def test_unknown_entity_is_rejected(self) -> None:
        self.corpus.orm["operations"][0]["entity"] = "Ghost"
        self.assert_rejected("entité inconnue « Ghost »")

    def test_unknown_entity_field_is_rejected(self) -> None:
        self.corpus.orm["operations"][0]["expect"]["entity"]["fields"]["colour"] = "bleu"
        self.assert_rejected("champ inconnu « colour » de Entry")

    # --- couverture et données -------------------------------------------------------

    def test_required_theme_must_be_covered(self) -> None:
        self.corpus.coverage["layers"]["dbal"].append("nested-savepoints")
        self.assert_rejected("thème dbal non couvert : nested-savepoints")

    def test_unknown_theme_is_rejected(self) -> None:
        self.corpus.case["covers"].append("telepathy")
        self.assert_rejected("thème inconnu « telepathy »")

    def test_non_synthetic_data_is_rejected(self) -> None:
        self.corpus.case["operations"][1]["params"] = [2, "jane.doe@example.com"]
        self.assert_rejected("donnée non synthétique")

    def test_dataset_is_loaded_into_sqlite(self) -> None:
        self.corpus.dataset["dialects"]["sqlite"]["schema"] = ["CREATE TABL ledger_entry (id INTEGER)"]
        self.assert_rejected("chargement SQLite")

    def test_dataset_initial_state_respects_constraints(self) -> None:
        self.corpus.dataset["initial_state"]["ledger_entry"]["values"].append([1, "doublon"])
        self.assert_rejected("chargement SQLite")

    def test_generated_rows_are_deterministic(self) -> None:
        self.corpus.dataset["generate"] = [
            {"table": "ledger_entry", "count": 3, "columns": {"id": {"from": 10, "step": 5}, "label": {"cycle": ["a", "b"]}}}
        ]
        self.corpus.write()
        rows = validate.dataset_rows(json.loads((self.corpus.dir / "datasets" / "ledger-v1.json").read_text("utf-8")))
        self.assertEqual(rows["ledger_entry"][1], [[1, "un"], [10, "a"], [15, "b"], [20, "a"]])


if __name__ == "__main__":
    unittest.main()
