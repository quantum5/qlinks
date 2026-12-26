from datetime import timedelta
from io import StringIO
from unittest.mock import patch

from django.core.management import call_command
from django.db import connection
from django.test import TestCase, override_settings
from django.utils import timezone

from qlinks.models import Link


@override_settings(QLINKS_CHECK_THROTTLE=0, QLINKS_BROKEN_EMAIL=True)
class CheckerTest(TestCase):
    def setUp(self):
        past = timezone.now() - timedelta(days=1)
        self.link = Link.objects.create(short='docs', long='https://example.org/old',
                                        is_working=True, last_check=past, next_check=past)
        self.row = Link.objects.filter(pk=self.link.pk)

    def run_check(self, check):
        with (
            patch('qlinks.models.check_url', side_effect=check) as fetch,
            patch('qlinks.management.commands.qlinks_check.send_broken_email') as notify,
        ):
            call_command('qlinks_check', stdout=StringIO())
            fetch.assert_called_once_with(self.link.long)
            return notify

    def test_edit_during_check(self):
        def check(url):
            self.row.update(long='https://example.org/new')
            return False

        self.run_check(check).assert_not_called()
        link = self.row.get()
        self.assertEqual(link.long, 'https://example.org/new')
        self.assertTrue(link.is_working)
        self.assertEqual(link.last_check, self.link.last_check)

    def test_deletion_during_check(self):
        def check(url):
            self.row.delete()
            return False

        self.run_check(check).assert_not_called()
        self.assertFalse(self.row.exists())

    def test_another_checker_finished_first(self):
        def check(url):
            self.row.update(next_check=timezone.now() + timedelta(days=1))
            return False

        self.run_check(check).assert_not_called()
        self.assertTrue(self.row.get().is_working)

    def test_skip_legacy_ftp_link(self):
        with connection.cursor() as cursor:
            column = connection.ops.quote_name('long')
            cursor.execute(f'UPDATE qlinks_link SET {column} = %s WHERE id = %s',
                           ['ftp://example.org/file', self.link.pk])

        with patch('qlinks.models.check_url') as fetch:
            call_command('qlinks_check', stdout=StringIO())
            fetch.assert_not_called()

    def test_new_failure(self):
        self.run_check(lambda url: False).assert_called_once_with(self.link)
        link = self.row.get()
        self.assertFalse(link.is_working)
        self.assertGreater(link.last_check, self.link.last_check)
        self.assertGreater(link.next_check, timezone.now())
