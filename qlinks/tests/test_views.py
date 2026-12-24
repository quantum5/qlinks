from django.test import TestCase, override_settings
from django.utils import timezone

from qlinks.models import Link


class ShortLinkTest(TestCase):
    def create_link(self, short, long='https://example.org/'):
        return Link.objects.create(short=short, long=long, is_working=True, last_check=timezone.now())

    @override_settings(QLINKS_POWERED_BY='Test shortener')
    def test_redirect(self):
        link = self.create_link('docs', 'https://example.org/guide?q=1#start')
        for method in (self.client.get, self.client.head):
            with self.subTest(method=method.__name__):
                response = method('/docs?ignored=1')
                self.assertEqual(response.status_code, 302)
                self.assertEqual(response['Location'], link.long)
                self.assertEqual(response['X-Powered-By'], 'Test shortener')
                self.assertEqual(response.content, b'')

    def test_empty_slug(self):
        link = self.create_link('')
        self.assertRedirects(self.client.get('/'), link.long, fetch_redirect_response=False)

    def test_nested_slug_and_encoded_destination(self):
        self.create_link('one/two+three', 'https://example.org/café%20menu')
        response = self.client.get('/one/two%2Bthree')
        self.assertEqual(response.status_code, 302)
        self.assertEqual(response['Location'], 'https://example.org/caf%C3%A9%20menu')

    def test_missing_and_deleted_links(self):
        self.assertEqual(self.client.get('/missing').status_code, 404)
        link = self.create_link('temporary')
        self.assertEqual(self.client.get('/temporary').status_code, 302)
        link.delete()
        self.assertEqual(self.client.get('/temporary').status_code, 404)

    def test_health_check(self):
        # An empty database is healthy, and a matching slug cannot shadow the route.
        for populated in (False, True):
            with self.subTest(populated=populated):
                if populated:
                    self.create_link('api/health_check')
                with self.assertNumQueries(1):
                    response = self.client.get('/api/health_check')
                self.assertEqual(response.status_code, 200)
                self.assertEqual(response.content, b'qlinks seems to work!')
