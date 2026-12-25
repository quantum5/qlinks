import re

from django.core.validators import RegexValidator, URLValidator
from django.db import models
from django.forms import CharField, SlugField, URLInput
from django.utils.translation import gettext_lazy as _

URL_SLUG_VALIDATOR = RegexValidator(r'^[-a-zA-Z0-9_/._~!$^\'()*+,;=:@]+\Z')


# Match the edge's redirect policy even for existing rows. URLValidator alone
# accepts FTPS and some ASCII control characters in paths.
validate_destination = RegexValidator(
    r'\A(?:https?|ftp)://[^\x00-\x1f\x7f]+\Z',
    flags=re.IGNORECASE | re.ASCII,
    message=_('Enter an absolute HTTP, HTTPS or FTP URL without control characters.'),
)


class DestinationURLField(models.URLField):
    default_validators = [validate_destination, URLValidator()]

    def formfield(self, **kwargs):
        # forms.URLField strips whitespace and supplies a missing scheme before
        # validators see the submitted value. Keep the URL widget, not coercion.
        return super().formfield(**{
            'form_class': CharField,
            'widget': URLInput,
            'strip': False,
            'validators': self.default_validators,
            **kwargs,
        })

    def get_db_prep_save(self, value, connection):
        # ORM writes (including bulk inserts and literal updates) skip full_clean().
        if not hasattr(value, 'as_sql'):
            value = self.clean(value, None)
        return super().get_db_prep_save(value, connection)


class ShortURLFormField(SlugField):
    default_validators = [URL_SLUG_VALIDATOR]


class ShortURLField(models.SlugField):
    default_validators = [URL_SLUG_VALIDATOR]

    def formfield(self, **kwargs):
        return super().formfield(**{
            'form_class': ShortURLFormField,
            **kwargs,
        })
