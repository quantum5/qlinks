from django.conf import settings
from django.core.exceptions import ValidationError
from django.http import HttpResponse, HttpResponseBadRequest, HttpResponseRedirect
from django.shortcuts import get_object_or_404

from qlinks.fields import validate_destination
from qlinks.models import Link


def short_link(request, path):
    link = get_object_or_404(Link.objects.values_list('long', flat=True), short=path)
    try:
        validate_destination(link)
    except ValidationError:
        return HttpResponseBadRequest()
    return HttpResponseRedirect(link, headers={
        'X-Powered-By': settings.QLINKS_POWERED_BY
    })


def health_check(request):
    Link.objects.exists()
    return HttpResponse('qlinks seems to work!')
