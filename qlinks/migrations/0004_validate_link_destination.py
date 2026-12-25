from django.db import migrations
import qlinks.fields


class Migration(migrations.Migration):

    dependencies = [
        ('qlinks', '0003_short_allow_slash'),
    ]

    operations = [
        # Only Python validation changed; keep the existing VARCHAR(512) column.
        migrations.SeparateDatabaseAndState(state_operations=[
            migrations.AlterField(
                model_name='link',
                name='long',
                field=qlinks.fields.DestinationURLField(max_length=512, verbose_name='long URL'),
            ),
        ]),
    ]
