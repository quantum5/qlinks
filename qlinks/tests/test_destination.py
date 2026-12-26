from django.core.exceptions import ValidationError
from django.db import connection, transaction
from django.forms import modelform_factory
from django.test import TestCase
from django.utils import timezone

from qlinks.models import Link


class DestinationTest(TestCase):
    form = modelform_factory(Link, fields=['long'])

    def test_absolute_urls(self):
        for url in ('http://example.org', 'HTTPS://example.org/é?q=1#frag',
                    'https://example.org/%0A'):
            with self.subTest(url=url):
                form = self.form(data={'long': url})
                self.assertTrue(form.is_valid(), form.errors)
                self.assertEqual(form.cleaned_data['long'], url)

    def test_invalid_destinations(self):
        for url in ('example.org', '//example.org', '/local', 'https://',
                    'ftp://example.org/file', 'FTP://example.org', 'ftps://example.org',
                    'javascript:alert(1)',
                    '\thttps://example.org', 'https://example.org/\r\n',
                    'https://example.org/a\x00b', 'https://example.org/a\x1fb',
                    'https://example.org/a\x7fb'):
            with self.subTest(url=url):
                self.assertIn('long', self.form(data={'long': url}).errors)
                with self.assertRaises(ValidationError) as error:
                    Link(long=url).full_clean(exclude=['is_working', 'last_check'])
                self.assertIn('long', error.exception.message_dict)

    def test_orm_writes_without_full_clean(self):
        with self.assertRaises(ValidationError), transaction.atomic():
            Link.objects.create(short='a', long='/local', is_working=True, last_check=timezone.now())
        with self.assertRaises(ValidationError), transaction.atomic():
            Link.objects.update(long='https://example.org/\x01')

    def test_legacy_destination_is_not_served(self):
        link = Link.objects.create(short='a', long='https://example.org',
                                   is_working=True, last_check=timezone.now())
        # Simulate a destination saved before validation was introduced.
        with connection.cursor() as cursor:
            column = connection.ops.quote_name('long')
            for url in ('/local', 'ftp://example.org/file'):
                with self.subTest(url=url):
                    cursor.execute(f'UPDATE qlinks_link SET {column} = %s WHERE id = %s', [url, link.pk])
                    response = self.client.get('/a')
                    self.assertEqual(response.status_code, 400)
                    self.assertNotIn('Location', response)
